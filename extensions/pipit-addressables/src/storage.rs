//! 读源只负责打开游标。目录、包格式、区间与校验均由调用侧统一处理。

use crate::pack::{invalid, valid_path};
use std::{
    fs,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
};

/// 只读发布版本。每次 `open` 必须返回从零开始、互不影响的独立游标。
/// 缺失资源返回 `io::ErrorKind::NotFound`。包需支持 64 位 `Start` 和 `End(0)`，
/// 不要在打开时复制整个包。读源和键独立借用，游标可借用任一方或双方，
/// 只在当前读取线程使用。实现此接口即自动满足 [`PackSource`]。
///
/// `open_with_source` 传入的键总是以 `/` 分隔的 UTF-8 相对路径。
/// 同一读源在整个生命周期内（包括克隆及延迟读取）必须指向同一份不可变发布版本。
///
/// # 禁止同步重入
/// `open` 和游标操作（包括 `Read`、`Seek` 和析构）可能在持有组索引、文件或像素页的
/// 初始化锁时执行。不得直接、通过别名或克隆、或等待其他线程同步回到正在初始化的
/// 缓存链，否则会死锁。即使读取不同文件，也可能需要同一目录中的同一组索引。
/// 读源应只访问底层存储；依赖资源等本次读取返回后再加载。
///
/// ```
/// use pipit_addressables::{AssetReadSource, NativeAddressables};
/// use std::{collections::BTreeMap, io::{self, Cursor, Read, Seek}, path::Path};
/// struct Assets(BTreeMap<String, Vec<u8>>);
/// impl AssetReadSource for Assets {
///     fn open(&self, path: &Path) -> io::Result<impl Read + Seek> {
///         let bytes = path.to_str().and_then(|key| self.0.get(key))
///             .ok_or(io::ErrorKind::NotFound)?;
///         Ok(Cursor::new(bytes.as_slice()))
///     }
/// }
/// let xml = br#"<catalog version="1" platform="android"/>"#;
/// let source = Assets(BTreeMap::from([("packs/catalog.xml".into(), xml.to_vec())]));
/// let assets = NativeAddressables::open_with_source(source, "packs/catalog.xml")?;
/// assert!(assets.catalog().files().is_empty());
/// # Ok::<(), io::Error>(())
/// ```
pub trait AssetReadSource {
    fn open(&self, path: &Path) -> io::Result<impl Read + Seek>;
}

/// 包、目录和解码器共享的读取约束，遵守 [`AssetReadSource`] 的全部读取契约。
/// 只在消费游标时将读源和键重借用到同一生命周期，允许 [`DynSource`] 擦除游标类型。
/// 具体读源应实现 [`AssetReadSource`]，其泛型转发仍保留两个独立生命周期。
pub trait PackSource {
    fn open_cursor<'a>(&'a self, path: &'a Path) -> io::Result<impl Read + Seek>;
}

impl<S: AssetReadSource + ?Sized> PackSource for S {
    fn open_cursor<'a>(&'a self, path: &'a Path) -> io::Result<impl Read + Seek> {
        self.open(path)
    }
}

// Only the source crosses threads.
trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

trait ErasedSource {
    fn open_boxed<'a>(&'a self, path: &'a Path) -> io::Result<Box<dyn ReadSeek + 'a>>;
}

impl<S: AssetReadSource> ErasedSource for S {
    fn open_boxed<'a>(&'a self, path: &'a Path) -> io::Result<Box<dyn ReadSeek + 'a>> {
        Ok(Box::new(self.open(path)?))
    }
}

/// 可跨线程共享的相对键读源，供需要统一 `NativeAddressables<DynSource>` 的宿主使用。
/// 每次成功打开只装箱一个独立游标，不复制包，也不要求游标为 `Send` 或 `'static`。
/// 实现 [`PackSource`] 而非 [`AssetReadSource`]；后者的只读版本与禁止同步重入契约仍适用。
pub struct DynSource(Box<dyn ErasedSource + Send + Sync>);

impl DynSource {
    /// 显式注入桌面文件时用 [`FsSource`]，不要传要求绝对路径的 [`DefaultSource`]。
    pub fn new(source: impl AssetReadSource + Send + Sync + 'static) -> Self {
        Self(Box::new(source))
    }

    /// 打开独立游标；游标存活期间保持对读源及相对键的共同借用。
    pub fn open<'a>(&'a self, path: &'a Path) -> io::Result<impl Read + Seek> {
        self.0.open_boxed(relative(path)?)
    }
}

impl PackSource for DynSource {
    fn open_cursor<'a>(&'a self, path: &'a Path) -> io::Result<impl Read + Seek> {
        self.open(path)
    }
}

/// 以受信、只读的发布目录为根的文件系统读源。只接受规范的相对键。
///
/// 保存的是规范化绝对路径，不是目录句柄。宿主必须保证在读源及其克隆生存期间，
/// 该根及所有祖先路径的绑定稳定，不能替换目录、改挂载或改指向，即便只在两次读取之间。
/// 每次打开检查根以下的链接，不防御检查与打开之间的并发替换。换版须使用新目录和新读源。
#[derive(Clone, Debug)]
pub struct FsSource {
    root: PathBuf,
}

impl FsSource {
    /// 构造时解析根目录的绝对路径，惰性打开和重新读取不再依赖当前工作目录。
    pub fn new(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = root.as_ref().canonicalize()?;
        if !root.metadata()?.is_dir() {
            return Err(invalid("资源根路径必须是目录"));
        }
        Ok(Self { root })
    }
}

impl AssetReadSource for FsSource {
    fn open(&self, path: &Path) -> io::Result<impl Read + Seek> {
        let key = path.to_str().ok_or_else(|| invalid("资源键必须是 UTF-8"))?;
        fs::File::open(source_file(&self.root, key)?)
    }
}

// 离线构建和运行时重开包共用：不跟随根目录以下的任何链接。
pub(crate) fn source_file(root: &Path, relative: &str) -> io::Result<PathBuf> {
    if !valid_path(relative) {
        return Err(invalid(format!("资源路径无效: {relative}")));
    }
    let mut path = root.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let kind = fs::symlink_metadata(&path)?.file_type();
        if kind.is_symlink() {
            return Err(invalid(format!("资源不支持符号链接: {}", path.display())));
        }
        if parts.peek().is_some() && !kind.is_dir() {
            return Err(invalid(format!("资源路径不是目录: {}", path.display())));
        }
        if parts.peek().is_none() && !kind.is_file() {
            return Err(invalid(format!("资源不是普通文件: {relative}")));
        }
    }
    Ok(path)
}

/// 仅供 `open(path)` 兼容入口默认使用。桌面要求已解析的绝对路径，不能作为
/// `open_with_source` 的相对键读源；显式注入应使用 [`FsSource::new`]。
/// 仅 Android 启用 `runtime` 时由此类型读取 APK 相对键。桌面发布路径及祖先
/// 的稳定性要求与 [`FsSource`] 相同。
///
/// ```
/// # #[cfg(not(target_os = "android"))]
/// # {
/// use pipit_addressables::{DefaultSource, catalog::AssetCatalog};
/// assert!(AssetCatalog::open_with_source(DefaultSource, "catalog.xml").is_err());
/// # }
/// ```
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultSource;

impl AssetReadSource for DefaultSource {
    fn open(&self, path: &Path) -> io::Result<impl Read + Seek> {
        if !path.is_absolute() || !fs::symlink_metadata(path)?.is_file() {
            return Err(invalid("资源必须是普通文件的绝对路径，不能是符号链接"));
        }
        fs::File::open(path)
    }
}

pub(crate) fn relative(path: &Path) -> io::Result<&Path> {
    if !path.to_str().is_some_and(valid_path) {
        return Err(invalid("资源键必须是规范的 UTF-8 相对路径"));
    }
    Ok(path)
}

// 虚拟键不可经 Path::join 引入 Windows 的反斜杠；本地绝对路径用原生规则。
pub(crate) fn sibling(root: &Path, name: &str) -> PathBuf {
    if root.is_absolute() || root.as_os_str().is_empty() {
        return root.join(name);
    }
    let mut key = root.as_os_str().to_owned();
    key.push("/");
    key.push(name);
    key.into()
}

// 仅兼容原有 Path 入口；注入的资源键绝不访问本地文件系统。
pub(crate) fn resolve(path: &Path) -> io::Result<PathBuf> {
    path.canonicalize()
}

// 单包入口必须在 canonicalize 跟随末端链接前检查它；目录引用的包直接由读源检查。
pub(crate) fn resolve_pack(path: &Path) -> io::Result<PathBuf> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("pak 必须是普通文件，不能是符号链接"));
    }
    resolve(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::ErrorKind, rc::Rc};

    struct Virtual;

    impl AssetReadSource for Virtual {
        fn open(&self, path: &Path) -> io::Result<impl Read + Seek> {
            match path.to_str() {
                Some("local") => Ok(io::Cursor::new(Rc::<[u8]>::from([42]))),
                Some("private") => Err(io::Error::new(ErrorKind::PermissionDenied, "denied")),
                _ => Err(ErrorKind::NotFound.into()),
            }
        }
    }

    #[test]
    fn erased_cursor_can_borrow_the_key() {
        struct Echo;
        impl AssetReadSource for Echo {
            fn open(&self, path: &Path) -> io::Result<impl Read + Seek> {
                Ok(io::Cursor::new(path.as_os_str().as_encoded_bytes()))
            }
        }
        let source = DynSource::new(Echo);
        let key = PathBuf::from("nested/asset");
        let mut cursor = source.open(&key).unwrap();
        let mut text = String::new();
        cursor.read_to_string(&mut text).unwrap();
        assert_eq!(text, "nested/asset");
    }

    #[test]
    fn erased_source_validates_before_open_and_preserves_source_errors() {
        let source = DynSource::new(Virtual);
        for key in [
            "", "/root", "../local", "a//b", "a/./b", "a\\b", "a\0b", "C:/x", "a#b",
        ] {
            let error = source.open(Path::new(key)).err().unwrap();
            assert_eq!(error.kind(), ErrorKind::InvalidData, "{key:?}");
        }
        let error = source.open(Path::new("private")).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
        assert_eq!(error.to_string(), "denied");
        let error = source.open(Path::new("missing")).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::NotFound);
        let mut byte = [0];
        source
            .open(Path::new("local"))
            .unwrap()
            .read_exact(&mut byte)
            .unwrap();
        assert_eq!(byte, [42]);
    }
}
