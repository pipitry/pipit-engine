//! 确定性打包与按文件随机读取；只有索引常驻内存，不展开整个包。

use crate::{DefaultSource, PackSource, storage};
use std::{
    collections::BTreeMap,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[cfg(any(feature = "build", feature = "pack"))]
mod build;
#[cfg(any(feature = "build", feature = "pack"))]
pub use build::build_pack;
#[cfg(any(feature = "build", feature = "pack"))]
pub(crate) use build::resolve_output;
use serde::{Deserialize, Serialize};

pub(crate) const MAGIC: &[u8; 8] = b"PIPPAK01";
const HEADER_SIZE: u64 = 28;
const MAX_INDEX_SIZE: u64 = 16 * 1024 * 1024;
/// 限制损坏包声明的分配量；当前格式按单文件解压，不用于超大流式视频。
pub const MAX_ASSET_SIZE: u64 = 512 * 1024 * 1024;

/// 逻辑地址到包内相对路径。多个地址可指向同一个资源。
pub type Addresses = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    Stored,
    Lz4,
    Zstd,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Entry {
    pub offset: u64,
    pub stored_size: u64,
    pub original_size: u64,
    pub compression: Compression,
    pub checksum: u32,
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    addresses: Addresses,
    files: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackReport {
    pub files: usize,
    pub compressed_files: usize,
    /// 实际重编码的图片数量，包括为满足尺寸上限而缩放的图片。
    pub reencoded_images: usize,
    /// 合入图集的子图数量；0 表示本组没有开启合图集。
    pub atlas_sprites: usize,
    /// 子图地址与页内区域；构建目录时写入 catalog。
    pub atlas: Vec<AtlasEntry>,
    /// 源文件字节；图片重编码发生在入包之前，因此可能大于 `original_bytes`。
    pub source_bytes: u64,
    /// 入包前字节，也是解压后运行时读到的字节。
    pub original_bytes: u64,
    pub pack_bytes: u64,
}

/// 合图集子图的地址与页内区域，构建目录时写入 catalog。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AtlasEntry {
    pub address: String,
    pub page: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub page_width: u32,
    pub page_height: u32,
}

/// 打开时只读取并校验索引；资源读取各自打开文件，没有共享 seek 锁。
pub struct AssetPack<S = DefaultSource> {
    source: S,
    path: PathBuf,
    pack: PackIndex,
}

/// 独立包与目录的惰性组共享同一实现；缓存中不保存游标，也不复制读源。
pub(crate) struct PackIndex {
    file_size: u64,
    index: Index,
}

pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// 目录和 pak 索引接受的规范路径，以 `/` 分隔 UTF-8 文件名。
///
/// ```
/// use pipit_addressables::pack::valid_path;
/// assert!(valid_path("图标/coin.png"));
/// assert!(!valid_path("icons/../outside.png"));
/// assert!(!valid_path("/absolute.png"));
/// ```
pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '#', '\0'])
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// 已经逐个验证过的路径不能同时充当文件和目录。
pub(crate) fn validate_file_paths<T>(files: &BTreeMap<String, T>) -> io::Result<()> {
    for path in files.keys() {
        for (end, _) in path.match_indices('/') {
            if files.contains_key(&path[..end]) {
                return Err(invalid(format!("资源文件与文件夹冲突: {path}")));
            }
        }
    }
    Ok(())
}

fn field<const N: usize>(header: &mut &[u8]) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    header.read_exact(&mut bytes)?;
    Ok(bytes)
}

impl AssetPack {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_path(DefaultSource, storage::resolve_pack(path.as_ref())?)
    }
}

impl<S: PackSource> AssetPack<S> {
    /// 从读源内的规范相对路径打开单个包，不经过本地路径解析。
    pub fn open_with_source(source: S, path: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_path(source, storage::relative(path.as_ref())?.to_owned())
    }

    fn from_path(source: S, path: PathBuf) -> io::Result<Self> {
        let pack = PackIndex::open(source.open_cursor(&path)?)?;
        Ok(Self { source, path, pack })
    }

    pub fn addresses(&self) -> &Addresses {
        self.pack.addresses()
    }

    pub fn entries(&self) -> &BTreeMap<String, Entry> {
        self.pack.entries()
    }

    /// 同步读取供原生运行时和离线工具使用。
    pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.pack.read(&self.source, &self.path, path)
    }
}

fn read_range(file: &mut (impl Read + Seek), offset: u64, size: usize) -> io::Result<Vec<u8>> {
    if file.seek(SeekFrom::Start(offset))? != offset {
        return Err(invalid("资源包定位偏移不符"));
    }
    let mut bytes = vec![0; size];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

impl PackIndex {
    pub(crate) fn open(mut file: impl Read + Seek) -> io::Result<Self> {
        let mut header = [0; HEADER_SIZE as usize];
        file.read_exact(&mut header)?;
        let mut header = header.as_slice();
        if &field::<8>(&mut header)? != MAGIC {
            return Err(invalid("资源包标识或版本不支持"));
        }
        let index_offset = u64::from_le_bytes(field(&mut header)?);
        let index_size = u64::from_le_bytes(field(&mut header)?);
        let checksum = u32::from_le_bytes(field(&mut header)?);
        let file_size = file.seek(SeekFrom::End(0))?;
        if index_offset < HEADER_SIZE
            || index_size > MAX_INDEX_SIZE
            || index_offset.checked_add(index_size) != Some(file_size)
        {
            return Err(invalid("资源包索引范围无效"));
        }
        let bytes = read_range(&mut file, index_offset, index_size as usize)?;
        if crc32fast::hash(&bytes) != checksum {
            return Err(invalid("资源包索引校验失败"));
        }
        let index: Index = serde_json::from_slice(&bytes)
            .map_err(|error| invalid(format!("资源包索引无效: {error}")))?;
        let mut ranges = Vec::with_capacity(index.files.len());
        for (path, entry) in &index.files {
            if !valid_path(path)
                || entry.original_size > MAX_ASSET_SIZE
                || entry.stored_size > MAX_ASSET_SIZE
                || entry.offset < HEADER_SIZE
                || entry
                    .offset
                    .checked_add(entry.stored_size)
                    .is_none_or(|end| end > index_offset)
                || (entry.compression == Compression::Stored
                    && entry.stored_size != entry.original_size)
                || (entry.compression != Compression::Stored
                    && (entry.stored_size == 0 || entry.stored_size >= entry.original_size))
            {
                return Err(invalid(format!("资源条目无效: {path}")));
            }
            ranges.push((entry.offset, entry.stored_size));
        }
        validate_file_paths(&index.files)?;
        ranges.sort_unstable();
        let mut end = HEADER_SIZE;
        for (offset, size) in ranges {
            if offset != end {
                return Err(invalid("资源数据范围重叠或不连续"));
            }
            end += size;
        }
        if end != index_offset {
            return Err(invalid("资源数据长度与索引不符"));
        }
        validate_addresses(&index.addresses, &index.files)?;
        Ok(Self { file_size, index })
    }

    pub(crate) fn addresses(&self) -> &Addresses {
        &self.index.addresses
    }

    pub(crate) fn entries(&self) -> &BTreeMap<String, Entry> {
        &self.index.files
    }

    fn entry(&self, path: &str) -> io::Result<&Entry> {
        self.index.files.get(path).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("包内资源不存在: {path}"))
        })
    }

    pub(crate) fn read(
        &self,
        source: &impl PackSource,
        pak: &Path,
        path: &str,
    ) -> io::Result<Vec<u8>> {
        let entry = self.entry(path)?;
        let mut file = source.open_cursor(pak)?;
        // 即使目标条目仍完整，也不能混用缓存索引和长度已变的包。
        if file.seek(SeekFrom::End(0))? != self.file_size {
            return Err(invalid("资源包长度已改变"));
        }
        let bytes = read_range(&mut file, entry.offset, entry.stored_size as usize)?;
        decode(entry, bytes)
    }
}

fn decode(entry: &Entry, bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    let decoded = match entry.compression {
        Compression::Stored => bytes,
        Compression::Lz4 => {
            // 声明长度来自索引，不满足 decompress 对最小输出长度的先决条件。
            let mut output = vec![0; entry.original_size as usize];
            let written = lz4_flex::block::decompress_into(&bytes, &mut output)
                .map_err(|error| invalid(format!("LZ4 解压失败: {error}")))?;
            output.truncate(written);
            output
        }
        Compression::Zstd => zstd::bulk::decompress(&bytes, entry.original_size as usize)
            .map_err(|error| invalid(format!("Zstd 解压失败: {error}")))?,
    };
    if decoded.len() as u64 != entry.original_size || crc32fast::hash(&decoded) != entry.checksum {
        return Err(invalid("资源长度或 CRC32 校验失败"));
    }
    Ok(decoded)
}

fn validate_addresses(addresses: &Addresses, files: &BTreeMap<String, Entry>) -> io::Result<()> {
    for (address, path) in addresses {
        if !valid_path(address) || !files.contains_key(path) || path.ends_with(".meta") {
            return Err(invalid(format!(
                "地址无效或目标不存在: {address} -> {path}"
            )));
        }
    }
    Ok(())
}
