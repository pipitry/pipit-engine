//! 同步、按需的原生文件与图像句柄。读取和解码都在调用线程执行。
#![forbid(unsafe_code)]

use crate::{
    DefaultSource, PackSource,
    cache::{Slot, cached},
    catalog::AssetCatalog,
    native_geometry::{URect, UVec2},
    pack::invalid,
};
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

/// 紧密排列的 RGBA8 页。编解码器不是原生数据契约的一部分。
#[derive(Debug, PartialEq, Eq)]
pub struct RgbaPage {
    size: UVec2,
    bytes: Vec<u8>,
}

impl RgbaPage {
    pub fn new(size: UVec2, bytes: Vec<u8>) -> io::Result<Self> {
        let length = (size.x as usize)
            .checked_mul(size.y as usize)
            .and_then(|n| n.checked_mul(4));
        if bytes.is_empty() || length != Some(bytes.len()) {
            return Err(invalid("RGBA8 页尺寸与字节数不符"));
        }
        Ok(Self { size, bytes })
    }

    pub fn width(&self) -> u32 {
        self.size.x
    }
    pub fn height(&self) -> u32 {
        self.size.y
    }
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width(), self.height())
    }
    pub fn as_raw(&self) -> &[u8] {
        &self.bytes
    }
    /// 移交解码器的原始分配，不复制像素。
    pub fn into_raw(self) -> Vec<u8> {
        self.bytes
    }
    pub fn pixels(&self) -> &[[u8; 4]] {
        self.bytes.as_chunks().0
    }
    pub fn get_pixel(&self, x: u32, y: u32) -> Option<&[u8; 4]> {
        if x >= self.width() || y >= self.height() {
            return None;
        }
        self.pixels()
            .get(y as usize * self.width() as usize + x as usize)
    }
}

/// 共享整页 RGBA8（从左上开始逐行排列，非预乘）和当前地址的半开像素区域。
/// 普通图片的区域覆盖整页；子图不复制或裁切像素。
#[derive(Clone, Debug)]
pub struct NativeImage {
    pub page: Arc<RgbaPage>,
    pub rect: URect,
}

#[derive(Default)]
struct FileCache {
    bytes: Slot<[u8]>,
    #[cfg(feature = "native-runtime")]
    page: Slot<RgbaPage>,
}

impl FileCache {
    fn bytes(&self, catalog: &AssetCatalog<impl PackSource>, path: &str) -> io::Result<Arc<[u8]>> {
        cached(&self.bytes, || catalog.read(path).map(Arc::from))
    }
}

struct Store<S> {
    catalog: AssetCatalog<S>,
    files: Mutex<HashMap<String, Arc<FileCache>>>,
}

/// 只读目录和成功加载的强句柄由所有克隆共享。读源为 `Send + Sync` 时可跨线程使用，
/// 不要求游标跨线程，也无需宿主调度器。
///
/// ```no_run
/// use pipit_addressables::NativeAddressables;
/// # fn main() -> std::io::Result<()> {
/// let assets = NativeAddressables::open("asset-packs/catalog.xml")?;
/// let bytes = assets.read("ui/hud/coin")?;
/// # #[cfg(feature = "native-runtime")] {
/// let image = assets.image("ui/hud/coin")?;
/// let page_bytes: &[u8] = image.page.as_raw();
/// let region = image.rect;
/// # }
/// # Ok(())
/// # }
/// ```
pub struct NativeAddressables<S = DefaultSource>(Arc<Store<S>>);

impl<S> Clone for NativeAddressables<S> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl NativeAddressables {
    /// 只解析 XML，首次访问组内文件时才打开包。
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Ok(Self::from_catalog(AssetCatalog::open(path)?))
    }
}

impl<S: PackSource> NativeAddressables<S> {
    /// 从自定义源读取目录和同目录的包。读源随缓存一起共享，无需实现 `Clone`。
    /// 页、文件及组索引可能嵌套初始化；包括通过克隆访问时，也需遵守
    /// [`crate::AssetReadSource`] 的禁止同步重入契约。
    pub fn open_with_source(source: S, path: impl AsRef<Path>) -> io::Result<Self> {
        Ok(Self::from_catalog(AssetCatalog::open_with_source(
            source, path,
        )?))
    }

    pub fn from_catalog(catalog: AssetCatalog<S>) -> Self {
        Self(Arc::new(Store {
            catalog,
            files: Mutex::default(),
        }))
    }

    /// 可在读包前用 `catalog().sprite(address)` 或 `catalog().atlas(group)` 查询布局。
    pub fn catalog(&self) -> &AssetCatalog<S> {
        &self.0.catalog
    }

    /// 按地址返回解压且已通过长度与 CRC32 校验的文件。子图地址返回整页编码字节。
    pub fn read(&self, address: &str) -> io::Result<Arc<[u8]>> {
        self.read_file(self.catalog().resolve(address)?)
    }

    /// 按包内原路径读取侧文件；只允许目录已登记的键，不拼接本地文件系统路径。
    pub fn read_file(&self, path: &str) -> io::Result<Arc<[u8]>> {
        if !self.catalog().files().contains_key(path) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("未知文件: {path}"),
            ));
        }
        self.file(path).bytes(self.catalog(), path)
    }

    /// 一次性读取。仅复用包索引，不查询或填充文件内容缓存。
    pub fn read_uncached(&self, address: &str) -> io::Result<Vec<u8>> {
        self.read_file_uncached(self.catalog().resolve(address)?)
    }

    /// 同 [`Self::read_uncached`]，按已登记的包内原路径读取（包括侧文件）。
    pub fn read_file_uncached(&self, path: &str) -> io::Result<Vec<u8>> {
        self.catalog().read(path)
    }

    /// 一次性解码 PNG/JPEG 整页，不持有编码字节或像素。子图区域仍由
    /// [`AssetCatalog::sprite`] 查询；调用方按物理路径复用已上传的页。
    #[cfg(feature = "native-runtime")]
    pub fn image_uncached(&self, address: &str) -> io::Result<RgbaPage> {
        let path = self.catalog().resolve(address)?;
        let bytes = self.read_file_uncached(path)?;
        self.decode_page(path, &bytes)
    }

    #[cfg(feature = "native-runtime")]
    fn decode_page(&self, path: &str, bytes: &[u8]) -> io::Result<RgbaPage> {
        let atlas = self.catalog().file_atlas(path)?;
        let expected = atlas.page_index(path).map(|i| {
            let size = atlas.pages[i].size;
            UVec2::new(size.x, size.y)
        });
        decode_image(bytes, expected)
    }

    /// 按地址解码 PNG/JPEG。同一文件所有别名和子图共享纹理页，但各自保留区域。
    #[cfg(feature = "native-runtime")]
    pub fn image(&self, address: &str) -> io::Result<NativeImage> {
        let catalog = self.catalog();
        let path = catalog.resolve(address)?;
        let atlas = catalog.file_atlas(path)?;
        let file = self.file(path);
        let page = cached(&file.page, || {
            let bytes = file.bytes(catalog, path)?;
            self.decode_page(path, &bytes).map(Arc::new)
        })?;
        let rect = atlas.sprites.get(address).map_or_else(
            || URect::new(0, 0, page.width(), page.height()),
            |sprite| {
                let r = sprite.rect;
                URect::new(r.min.x, r.min.y, r.max.x, r.max.y)
            },
        );
        Ok(NativeImage { page, rect })
    }

    /// 按包内原路径移除所有别名共享的文件和像素槽。返回是否移除了槽；
    /// 已发出的句柄及在途读取仍有效，旧槽完成时不会重新插入缓存。
    pub fn evict_file(&self, path: &str) -> bool {
        self.0
            .files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(path)
            .is_some()
    }

    /// 释放所有文件内容和像素的缓存引用，不影响已发出的句柄、在途读取或包索引。
    /// 切换发布版本时应重新打开目录。
    pub fn clear_cache(&self) {
        self.0
            .files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// 当前按真实路径持有的文件缓存槽数，不含已驱逐但仍在外部使用的引用。
    pub fn cached_files(&self) -> usize {
        self.0
            .files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    // 全局锁只负责按真实路径选槽。文件 I/O、解压和解码在各自槽内完成。
    fn file(&self, path: &str) -> Arc<FileCache> {
        let mut files = self.0.files.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(file) = files.get(path) {
            return Arc::clone(file);
        }
        let file = Arc::new(FileCache::default());
        files.insert(path.to_owned(), Arc::clone(&file));
        file
    }
}

#[cfg(feature = "native-runtime")]
fn decode_image(bytes: &[u8], expected: Option<UVec2>) -> io::Result<RgbaPage> {
    use crate::{config::MAX_IMAGE_SIZE, pack::MAX_ASSET_SIZE};
    use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
    use std::io::Cursor;
    let Ok(format @ (ImageFormat::Png | ImageFormat::Jpeg)) = image::guess_format(bytes) else {
        return Err(invalid("原生像素解码只支持 PNG/JPEG"));
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIZE);
    limits.max_image_height = Some(MAX_IMAGE_SIZE);
    limits.max_alloc = Some(MAX_ASSET_SIZE);
    reader.limits(limits);
    let error = |e| invalid(format!("图片解码失败: {e}"));
    let decoder = reader.into_decoder().map_err(error)?;
    let (w, h) = decoder.dimensions();
    if expected.is_some_and(|size| size != UVec2::new(w, h)) {
        return Err(invalid("图集页尺寸与目录不符"));
    }
    // 解码器的原始通道和转换后的 RGBA8 各自设限，不能只检查压缩文件长度。
    if w == 0
        || h == 0
        || decoder.total_bytes() > MAX_ASSET_SIZE
        || u64::from(w) * u64::from(h) * 4 > MAX_ASSET_SIZE
    {
        return Err(invalid("图片尺寸或解码字节数超限"));
    }
    let rgba = DynamicImage::from_decoder(decoder)
        .map_err(error)?
        .into_rgba8();
    RgbaPage::new(UVec2::new(w, h), rgba.into_raw())
}
