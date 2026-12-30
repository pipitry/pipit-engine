use crate::save_protocol::{self, Generation};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{fmt, path::Path, sync::Mutex, time::Duration};

#[path = "finite.rs"]
mod finite;

/// SQLite application ID used by [`SaveStore::open`] (ASCII `PIPT`).
pub const DEFAULT_APPLICATION_ID: i32 = 0x5049_5054;
const SCHEMA: u32 = 1;
const MAX_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;

/// 存档读写、校验、迁移与并发控制错误。
#[derive(Debug)]
pub enum SaveError {
    /// 底层 SQLite 操作错误。
    Database(DatabaseError),
    /// 目录创建或文件系统 I/O 错误。
    Io(std::io::Error),
    /// JSON 序列化、反序列化或非有限浮点拒绝错误。
    Codec(serde_json::Error),
    /// 标识、校验和、数据库身份或业务语义校验失败。
    Invalid(String),
    /// 数据库架构或文档版本高于当前构建支持的版本。
    FutureVersion { found: u32, supported: u32 },
    /// 乐观锁修订号冲突：数据库已被另一写入者推进。
    Conflict { expected: u64, actual: u64 },
}

/// 封装底层 SQLite 错误，避免直接向消费端暴露 `rusqlite` 类型。
#[derive(Debug)]
pub struct DatabaseError(rusqlite::Error);

impl SaveError {
    /// 返回稳定错误分类标识，供日志或上层诊断使用。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Database(_) => "database",
            Self::Io(_) => "io",
            Self::Codec(_) => "codec",
            Self::Invalid(_) => "validation",
            Self::FutureVersion { .. } => "future_version",
            Self::Conflict { .. } => "revision_conflict",
        }
    }

    /// 是否由 SQLite 锁竞争或忙等待超时引起。
    pub fn is_locked(&self) -> bool {
        matches!(self, Self::Database(e) if matches!(e.0.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)))
    }

    /// 是否为数据库层错误。
    pub fn is_database_error(&self) -> bool {
        matches!(self, Self::Database(_))
    }

    /// 判断错误是否应阻断同一存档库上的后续操作；单列解码错误不应阻断同帧其他文档。
    pub fn blocks_store(&self) -> bool {
        matches!(self, Self::Database(e) if e.0.sqlite_error().is_some())
            || matches!(self, Self::Conflict { .. } | Self::Io(_))
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(e) => write!(f, "SQLite: {}", e.0),
            Self::Io(e) => write!(f, "存档文件: {e}"),
            Self::Codec(e) => write!(f, "存档解码: {e}"),
            Self::Invalid(e) => f.write_str(e),
            Self::FutureVersion { found, supported } => write!(
                f,
                "存档版本 {found} 高于支持版本 {supported}，请使用更新的游戏"
            ),
            Self::Conflict { expected, actual } => write!(
                f,
                "存档已被另一实例修改（预期 {expected}，实际 {actual}），未覆盖磁盘数据"
            ),
        }
    }
}
impl std::error::Error for SaveError {}
impl From<rusqlite::Error> for SaveError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(DatabaseError(e))
    }
}
impl From<std::io::Error> for SaveError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<serde_json::Error> for SaveError {
    fn from(e: serde_json::Error) -> Self {
        Self::Codec(e)
    }
}

/// 存档操作统一结果类型。
pub type Result<T> = std::result::Result<T, SaveError>;

/// 可持久化文档契约。
///
/// `KEY` 是持久化标识，不使用 Rust 类型名。字段或语义变更时提高 `VERSION` 并实现迁移。
pub trait SaveDocument: Serialize + DeserializeOwned {
    const KEY: &'static str;
    const VERSION: u32;

    /// 校验文档业务语义，在写入前与普通读档后调用。
    fn validate(&self) -> Result<()> {
        Ok(())
    }

    /// 迁移仅处理内存数据；成功读档也不会隐式改写原档。
    fn migrate(version: u32, value: Value) -> Result<Value> {
        if version == Self::VERSION {
            Ok(value)
        } else {
            Err(SaveError::Invalid(format!(
                "{} 不支持从版本 {version} 迁移",
                Self::KEY
            )))
        }
    }
}

/// 事务批次中的单条变更。
///
/// 批次在进入数据库前已完成有限浮点校验、序列化和往返语义验证；构造器不允许写入不合法文档。
pub struct Change {
    scope: String,
    target: Target,
}

enum Target {
    /// payload 为 None 时写入墓碑。
    Document {
        key: &'static str,
        version: u32,
        payload: Option<Vec<u8>>,
    },
    /// scope 作为前缀，物理删除其下全部文档及历史代。
    Prefix,
}

fn valid_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 160 || key.chars().any(char::is_control) {
        return Err(SaveError::Invalid(
            "存档标识为空、过长或包含控制字符".into(),
        ));
    }
    Ok(())
}

impl Change {
    /// 构造写入变更：先校验语义，再过滤非有限浮点并序列化，最后反解复验。
    pub fn put<T: SaveDocument>(scope: impl Into<String>, document: &T) -> Result<Self> {
        let scope = scope.into();
        valid_key(&scope)?;
        valid_key(T::KEY)?;
        if T::VERSION == 0 {
            return Err(SaveError::Invalid("文档版本必须从 1 开始".into()));
        }
        document.validate()?;
        let payload = serde_json::to_vec(&finite::Finite(document))?;
        if payload.len() > MAX_DOCUMENT_BYTES {
            return Err(SaveError::Invalid("存档文档超过 16 MiB".into()));
        }
        // 自定义序列化和字段默认值也可能改变语义。发布版同样在事务前验证实际载荷。
        let decoded: T = serde_json::from_slice(&payload)?;
        decoded.validate()?;
        Ok(Self {
            scope,
            target: Target::Document {
                key: T::KEY,
                version: T::VERSION,
                payload: Some(payload),
            },
        })
    }

    /// 构造删除变更；墓碑也进入历史，删除后的正常读取不会把上一代复活。
    pub fn remove<T: SaveDocument>(scope: impl Into<String>) -> Result<Self> {
        let scope = scope.into();
        valid_key(&scope)?;
        valid_key(T::KEY)?;
        if T::VERSION == 0 {
            return Err(SaveError::Invalid("文档版本必须从 1 开始".into()));
        }
        Ok(Self {
            scope,
            target: Target::Document {
                key: T::KEY,
                version: T::VERSION,
                payload: None,
            },
        })
    }

    /// 物理删除 scope 以 `prefix` 开头的全部文档和历史代，不读取旧内容、不检查版本或校验和。
    /// 用于整体丢弃可再生数据；同一批次不能再写入该前缀下的文档。
    pub fn discard_prefix(prefix: impl Into<String>) -> Result<Self> {
        let scope = prefix.into();
        valid_key(&scope)?;
        Ok(Self {
            scope,
            target: Target::Prefix,
        })
    }
}

/// 读档返回值，标明是否回退到了上一代快照。
pub struct Loaded<T> {
    pub value: T,
    /// 为 true 时应告知用户使用了上一代完整快照。
    pub recovered: bool,
}

/// 事务性 SQLite 存档库句柄。
///
/// 克隆只复制 Arc，所有句柄共用同一 SQLite 连接，读写通过 Mutex 串行执行。
/// 克隆或加锁都不会排空尚未执行的后台任务。需要读取最新提交时，宿主应先等待写入回执。
/// 写入使用 revision 乐观锁，防止两个进程相互覆盖。
#[derive(Clone)]
pub struct SaveStore {
    connection: std::sync::Arc<Mutex<Connection>>,
}

impl SaveStore {
    /// 是否为同一连接的克隆。即使路径或修订号相同，重新打开的连接也不是同一来源。
    pub fn same_connection(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.connection, &other.connection)
    }

    /// 打开或初始化位于 `path` 的 SQLite 存档库，父目录不存在时自动创建。
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_application_id(path, DEFAULT_APPLICATION_ID)
    }

    /// 创建时写入、重开时严格匹配指定的 SQLite application_id，不迁移其他应用的库。
    /// 旧应用须持续传入原标识；零保留给未初始化的数据库。
    pub fn open_with_application_id(path: impl AsRef<Path>, application_id: i32) -> Result<Self> {
        if application_id == 0 {
            return Err(SaveError::Invalid("存档应用标识不能为零".into()));
        }
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        Self::initialize(Connection::open(path)?, application_id)
    }

    /// 创建纯内存 SQLite 存档库，适用于无头测试或临时会话。
    pub fn in_memory() -> Result<Self> {
        Self::initialize(Connection::open_in_memory()?, DEFAULT_APPLICATION_ID)
    }

    fn initialize(mut connection: Connection, application_id: i32) -> Result<Self> {
        connection.busy_timeout(Duration::from_millis(100))?;
        let version: u32 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA {
            return Err(SaveError::FutureVersion {
                found: version,
                supported: SCHEMA,
            });
        }
        let identity: i32 = connection.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let tables: u32 = connection.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )?;
        if (version > 0 && identity != application_id)
            || (version == 0 && (tables != 0 || identity != 0))
        {
            return Err(SaveError::Invalid(
                "文件不是受支持的游戏存档，未修改原文件".into(),
            ));
        }
        let integrity: String = connection.pragma_query_value(None, "quick_check", |r| r.get(0))?;
        if integrity != "ok" {
            return Err(SaveError::Invalid(format!(
                "数据库完整性检查失败: {integrity}"
            )));
        }
        if version == 0 {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch("CREATE TABLE save_meta (singleton INTEGER PRIMARY KEY CHECK(singleton=1), revision INTEGER NOT NULL CHECK(revision>=0));
                INSERT INTO save_meta VALUES (1,0);
                CREATE TABLE documents (scope TEXT NOT NULL, key TEXT NOT NULL, revision INTEGER NOT NULL, version INTEGER NOT NULL, payload BLOB, digest BLOB NOT NULL, PRIMARY KEY(scope,key,revision));")?;
            tx.pragma_update(None, "application_id", application_id)?;
            tx.pragma_update(None, "user_version", SCHEMA)?;
            tx.commit()?;
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        Ok(Self {
            connection: std::sync::Arc::new(Mutex::new(connection)),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.connection
            .lock()
            .map_err(|_| SaveError::Invalid("存档连接锁已损坏".into()))
    }

    /// 读取当前全局乐观锁修订号。
    pub fn revision(&self) -> Result<u64> {
        Ok(self.lock()?.query_row(
            "SELECT revision FROM save_meta WHERE singleton=1",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64)
    }

    /// 按两代校验策略读取文档，并调用 [`SaveDocument::validate`] 复核语义。
    pub fn load<T: SaveDocument>(&self, scope: &str) -> Result<Option<Loaded<T>>> {
        self.load_with(scope, |decoded: T| {
            decoded.validate()?;
            Ok(decoded)
        })
    }

    /// 在两代快照选择内校验并转换文档，保留成功的准备结果，避免宿主再次预检。
    /// `prepare` 代替 `T::validate`，必须完成该文档的语义校验；返回错误时尝试上一代。
    pub fn load_with<T: SaveDocument, R>(
        &self,
        scope: &str,
        prepare: impl Fn(T) -> Result<R>,
    ) -> Result<Option<Loaded<R>>> {
        self.load_snapshot(scope, prepare).map(|(_, value)| value)
    }

    /// As `load_with`, returning the revision of the same SQLite snapshot.
    /// No deserializer, migration or application callback runs under the connection lock.
    pub fn load_snapshot<T: SaveDocument, R>(
        &self,
        scope: &str,
        prepare: impl Fn(T) -> Result<R>,
    ) -> Result<(u64, Option<Loaded<R>>)> {
        valid_key(scope)?;
        let (revision, records) = {
            let mut connection = self.lock()?;
            let tx = connection.transaction()?;
            let revision = tx.query_row(
                "SELECT revision FROM save_meta WHERE singleton=1",
                [],
                |r| r.get::<_, i64>(0),
            )? as u64;
            let records = tx.prepare("SELECT version,payload,digest FROM documents WHERE scope=?1 AND key=?2 ORDER BY revision DESC LIMIT 2")?
                .query_map(params![scope, T::KEY], |r| Ok((r.get::<_, u32>(0)?,r.get::<_, Option<Vec<u8>>>(1)?,r.get::<_, Vec<u8>>(2)?)))?
                .collect::<Vec<_>>();
            tx.commit()?;
            (revision, records)
        };
        let mut rows = records.into_iter();
        save_protocol::load_two(|| {
            let Some((version, payload, digest)) = rows.next().transpose()? else {
                return Ok(Generation::Missing);
            };
            if !save_protocol::supported(version, T::VERSION) {
                return Ok(Generation::Future(SaveError::FutureVersion {
                    found: version,
                    supported: T::VERSION,
                }));
            }
            let Some(payload) = payload else {
                let valid = (checksum(scope, T::KEY, version, None) == digest)
                    .then_some(())
                    .ok_or_else(|| SaveError::Invalid(format!("{scope}/{} 删除标记损坏", T::KEY)));
                return Ok(Generation::Tombstone(valid));
            };
            let decode = || -> Result<R> {
                if payload.len() > MAX_DOCUMENT_BYTES
                    || checksum(scope, T::KEY, version, Some(&payload)) != digest
                {
                    return Err(SaveError::Invalid(format!(
                        "{scope}/{} 校验和不匹配",
                        T::KEY
                    )));
                }
                let value = T::migrate(version, serde_json::from_slice(&payload)?)?;
                prepare(serde_json::from_value(value)?)
            };
            Ok(match decode() {
                Err(error @ SaveError::FutureVersion { .. }) => Generation::Future(error),
                result => Generation::Document(result),
            })
        })
        .map(|loaded| {
            (
                revision,
                loaded.map(|(value, recovered)| Loaded { value, recovered }),
            )
        })
    }

    /// 同一事务内提交全局进度与模式档。任一语句、锁或磁盘错误都会回滚整个批次。
    pub fn commit(&self, expected: u64, changes: Vec<Change>) -> Result<u64> {
        if changes.is_empty() || changes.len() > 64 {
            return Err(SaveError::Invalid("存档批次必须包含 1–64 个变更".into()));
        }
        let mut keys = std::collections::HashSet::new();
        for change in &changes {
            let Target::Document { key, .. } = change.target else {
                continue;
            };
            let discarded = changes.iter().any(|other| {
                matches!(other.target, Target::Prefix) && change.scope.starts_with(&other.scope)
            });
            if discarded || !keys.insert((&change.scope, key)) {
                return Err(SaveError::Invalid("同一批次重复修改同一文档".into()));
            }
        }
        let mut connection = self.lock()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actual = tx.query_row(
            "SELECT revision FROM save_meta WHERE singleton=1",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64;
        if expected != actual {
            return Err(SaveError::Conflict { expected, actual });
        }
        let next = actual
            .checked_add(1)
            .filter(|v| *v <= i64::MAX as u64)
            .ok_or_else(|| SaveError::Invalid("存档修订号溢出".into()))?;
        for Change { scope, target } in changes {
            let Target::Document {
                key,
                version,
                payload,
            } = target
            else {
                tx.execute(
                    "DELETE FROM documents WHERE substr(scope,1,length(?1))=?1",
                    [&scope],
                )?;
                continue;
            };
            let previous: Option<u32> = tx.query_row("SELECT version FROM documents WHERE scope=?1 AND key=?2 ORDER BY revision DESC LIMIT 1", params![scope, key], |r| r.get(0)).optional()?;
            if let Some(found) = previous.filter(|v| !save_protocol::supported(*v, version)) {
                return Err(SaveError::FutureVersion {
                    found,
                    supported: version,
                });
            }
            let digest = checksum(&scope, key, version, payload.as_deref());
            tx.execute(
                "INSERT INTO documents VALUES (?1,?2,?3,?4,?5,?6)",
                params![scope, key, next as i64, version, payload, digest],
            )?;
            tx.execute("DELETE FROM documents WHERE scope=?1 AND key=?2 AND revision NOT IN (SELECT revision FROM documents WHERE scope=?1 AND key=?2 ORDER BY revision DESC LIMIT 2)", params![scope, key])?;
        }
        tx.execute(
            "UPDATE save_meta SET revision=?1 WHERE singleton=1",
            [next as i64],
        )?;
        tx.commit()?;
        Ok(next)
    }
}

fn checksum(scope: &str, key: &str, version: u32, payload: Option<&[u8]>) -> Vec<u8> {
    let mut hash = blake3::Hasher::new();
    for part in [
        scope.as_bytes(),
        key.as_bytes(),
        &version.to_le_bytes(),
        payload.unwrap_or_default(),
    ] {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize().as_bytes().to_vec()
}

/// 宿主可保留的存档打开诊断，失败时不应回退为空档。
#[derive(Default)]
pub struct SaveOpenError(pub Option<String>);

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
