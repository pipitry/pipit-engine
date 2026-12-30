# pipit-save

独立的 Pipit SQLite 事务性存档插件。显式选择 `storage` 特性启用 Serde、SQLite 与 BLAKE3，默认只导出无依赖的 `save_protocol`，不依赖游戏业务、渲染器、窗口宿主、音频或 Addressables。应用层、无头工具和独立库直接依赖 `pipit-save`。

iOS 链接系统 SQLite，避免将上游文件系统探测 API 编入应用；其他平台的 SQLite 随库编译，运行时无需安装 `sqlite3` 命令。

宿主负责在完整帧边界捕获状态、决定何时保存，以及在资源加载完成后恢复 ECS。插件提供版本化文档、事务提交、两代快照恢复与完整性校验，不会反射序列化整个 World。

## 快速开始

```rust,no_run
use pipit_save::{Change, SaveDocument, SaveStore};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Settings {
    music_enabled: bool,
}

impl SaveDocument for Settings {
    const KEY: &'static str = "settings";
    const VERSION: u32 = 1;
}

let store = SaveStore::open("player/saves.sqlite3").unwrap();
let revision = store.revision().unwrap();
let old = store.load::<Settings>("player/default").unwrap();
let next_revision = store
    .commit(
        revision,
        vec![Change::put("player/default", &Settings { music_enabled: true }).unwrap()],
    )
    .unwrap();
```

## 持久化契约

`SaveStore::open` 和 `in_memory` 默认使用 `PIPT`（`0x50495054`）。通过 `SaveStore::open_with_application_id(path, id)` 配置宿主专属的非零 SQLite ID。打开失败时可用 `SaveOpenError` 记录诊断，不能当作空档。首次创建与以后打开必须使用同一个非零 `i32`。旧应用继续传原值（例如 `0x4445_4d4f`，即 `DEMO`），不自动认领、改写或删除异库。

- `(scope, SaveDocument::KEY)` 唯一标识一个文档。`KEY` 使用稳定业务名，不能使用 Rust 类型名或 Entity 编号。不同模式使用不同 scope；增加设置、背包、成就等文档只需实现 `SaveDocument`。
- `validate` 校验语义，`migrate(old_version, Value)` 完成逐版本迁移。改变字段或含义必须提升 `VERSION`。读取与迁移不隐式改写磁盘，只有显式 `commit` 才提交。
- `load_with(scope, prepare)` 用于需要将文档转换为已验证运行状态的宿主：回调代替 `validate` 完成语义校验和转换，其结果直接作为 `Loaded::value` 返回。准备失败仍会尝试上一代，避免先完整校验、丢弃结果、再恢复一次；普通 `load` 复用同一读取流程并调用 `validate`。
- 一次 `commit(expected_revision, changes)` 可同时更新全局进度和模式快照；立即事务、WAL、`synchronous=FULL` 保证成功整批可见，SQL/锁/磁盘错误整批回滚。保存期间同步阻塞调用线程，锁等待上限 100 ms；序列化和磁盘刷盘时间另计。
- `revision` 是整个数据库的乐观锁。持有本次会话读到的 `revision`，提交成功后替换为返回值；冲突时停止写入并重新打开，不能临时重读 `revision` 后覆盖他人进度。批量读取时比较读取前后的 `revision`，变更则放弃本批读取。
- 每个文档保留最近两代，BLAKE3 校验和覆盖 `scope`、`KEY`、版本与 payload。最新快照损坏时按 Kani 形式化验证的 `pipit_save::save_protocol::load_two` 状态机尝试上一代并返回 `Loaded::recovered`，宿主必须告知用户。两个副本都坏时保留错误，不生成默认档。
- `Change::remove` 写入带校验的墓碑；读到有效墓碑返回 `None`，不复活上一局。损坏墓碑、更新的数据库/文档版本、外来 SQLite 文件均报错。
- `Change::discard_prefix(prefix)` 在同一事务中物理删除 `scope` 以该前缀开头的全部文档和历史代，不读取内容、不检查版本或校验和，用于整体丢弃可再生数据。同一批次不能再写入该前缀下的文档；前缀以 `/` 结尾时不会命中同名的父 scope。
- 数据库格式版本与文档版本分离。首次打开设置 `application_id` / `user_version`；已有文件先检查身份与 `quick_check`。校验和用于发现损坏，不是防作弊签名。
- 单文档上限 16 MiB，单事务 1–64 个不同文档。新 payload 经有限浮点过滤、序列化、反解再次校验后才允许写入，防止 `NaN` / `±inf` 等成为不可读的新档。

关闭应用后可直接复制 `saves.sqlite3` 备份；运行期间 SQLite 可能还有 `-wal`/`-shm`，不能只复制主文件。两代快照位于同一数据库，不能修复整文件、文件系统或存储设备损坏；此时保留文件和诊断，使用外部备份恢复。

## 验证

```sh
cargo test --locked -p pipit-save --features storage
```

测试包括多模式隔离、事务写入故障回滚、过期 revision、迁移不改原档、校验恢复/未来版本拒绝、墓碑、前缀丢弃、proptest 随机操作序列和真实文件重开。核心两代恢复状态机与整数键边界由 `pipit_save::save_protocol` 的 Kani 证明覆盖（`cargo kani -p pipit-save --no-default-features --lib`，2 harnesses / 10 covers）。

## License

Licensed under [MITNC-1.0](LICENSE).
