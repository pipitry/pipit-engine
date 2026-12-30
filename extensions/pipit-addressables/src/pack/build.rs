//! 确定性打包；与运行时共用 pak 格式、索引和校验。

use super::{
    AtlasEntry, Compression, Entry, HEADER_SIZE, Index, MAGIC, MAX_ASSET_SIZE, MAX_INDEX_SIZE,
    PackReport, invalid, validate_addresses,
};
use crate::{
    atlas::build_atlas,
    config::GroupConfig,
    images::{EncodeEffort, ImageEncoding, ImageRule},
    storage::source_file,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// 读取源文件并限制单文件上限；图集子图与普通文件共用。
fn read_source(source: &Path, path: &str) -> io::Result<Vec<u8>> {
    let mut input = File::open(source_file(source, path)?)?;
    if input.metadata()?.len() > MAX_ASSET_SIZE {
        return Err(invalid(format!("资源超过 512 MiB: {path}")));
    }
    let mut raw = Vec::new();
    Read::by_ref(&mut input)
        .take(MAX_ASSET_SIZE + 1)
        .read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_ASSET_SIZE {
        return Err(invalid(format!("资源超过 512 MiB: {path}")));
    }
    Ok(raw)
}

pub(crate) fn resolve_output(
    source: &Path,
    output: &Path,
    label: &str,
    outside_error: &str,
) -> io::Result<PathBuf> {
    let output = std::path::absolute(output)?;
    let parent = output
        .parent()
        .ok_or_else(|| invalid(format!("{label}缺少父目录")))?
        .canonicalize()?;
    let output = parent.join(
        output
            .file_name()
            .ok_or_else(|| invalid(format!("{label}缺少名称")))?,
    );
    if output.starts_with(source) || output.is_symlink() {
        return Err(invalid(outside_error));
    }
    Ok(output)
}

struct GroupAssets {
    plain: BTreeSet<String>,
    sprites: BTreeMap<String, Vec<String>>,
}

struct PackedPages {
    pages: Vec<(String, Vec<u8>)>,
    atlas_entries: Vec<AtlasEntry>,
}

fn partition_group_assets(group: &GroupConfig, images: &ImageRule) -> io::Result<GroupAssets> {
    // 图集组：带地址的 PNG 合页入包，其余文件原样；地址指向页而不是源文件。
    let mut plain = BTreeSet::new();
    let mut sprites: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for asset in &group.assets {
        if group.is_atlas_source(&asset.path) {
            let Some(address) = &asset.address else {
                return Err(invalid(format!("图集组的 PNG 必须有地址: {}", asset.path)));
            };
            sprites
                .entry(asset.path.clone())
                .or_default()
                .push(address.clone());
        } else {
            plain.insert(asset.path.clone());
        }
    }
    let mut output_paths = BTreeSet::new();
    for path in &plain {
        if !output_paths.insert(images.output_path(path)) {
            return Err(invalid(format!("图片转换后的路径冲突: {path}")));
        }
    }
    Ok(GroupAssets { plain, sprites })
}

fn pack_atlas_pages(
    source: &Path,
    group: &GroupConfig,
    images: &ImageRule,
    assets: &GroupAssets,
    index: &mut Index,
    report: &mut PackReport,
) -> io::Result<PackedPages> {
    let Some(rule) = &group.atlas else {
        return Ok(PackedPages {
            pages: Vec::new(),
            atlas_entries: Vec::new(),
        });
    };
    if assets.sprites.is_empty() {
        return Ok(PackedPages {
            pages: Vec::new(),
            atlas_entries: Vec::new(),
        });
    }
    let mut decoded = Vec::with_capacity(assets.sprites.len());
    for (path, addresses) in &assets.sprites {
        let raw = read_source(source, path)?;
        report.source_bytes += raw.len() as u64;
        decoded.push((addresses[0].clone(), images.decode_scaled(&raw)?.to_rgba8()));
    }
    let atlas = build_atlas(decoded, rule, images.effort.unwrap_or(EncodeEffort::Normal))?;
    let names: Vec<String> = (0..atlas.pages.len())
        .map(|index| format!("atlas/{}-{index}.png", group.name))
        .collect();
    if names.iter().any(|page| assets.plain.contains(page)) {
        return Err(invalid(format!(
            "图集页路径与源文件冲突: {}",
            names.first().map(String::as_str).unwrap_or_default()
        )));
    }
    report.atlas_sprites = atlas.sprites.len();
    let mut atlas_entries = Vec::new();
    for sprite in &atlas.sprites {
        let (_, size) = &atlas.pages[sprite.page];
        let source_path = &index.addresses[&sprite.address];
        // 同一源文件的所有别名复用同一页内区域。
        for address in &assets.sprites[source_path] {
            atlas_entries.push(AtlasEntry {
                address: address.clone(),
                page: names[sprite.page].clone(),
                x: sprite.x,
                y: sprite.y,
                width: sprite.width,
                height: sprite.height,
                page_width: *size,
                page_height: *size,
            });
            index
                .addresses
                .insert(address.clone(), names[sprite.page].clone());
        }
    }
    let pages = names
        .into_iter()
        .zip(atlas.pages.into_iter().map(|(bytes, _)| bytes))
        .collect();
    Ok(PackedPages {
        pages,
        atlas_entries,
    })
}

fn write_pack_entry(
    file: &mut File,
    source: &Path,
    group: &GroupConfig,
    images: &ImageRule,
    path: &str,
    page_bytes: Option<&[u8]>,
    report: &mut PackReport,
) -> io::Result<Entry> {
    report.files += 1;
    let mut raw = match page_bytes {
        Some(bytes) => bytes.to_vec(),
        None => {
            let raw = read_source(source, path)?;
            report.source_bytes += raw.len() as u64;
            raw
        }
    };
    if page_bytes.is_none()
        && images.applies_to(path)
        && let Some(encoded) = images
            .encode(&raw)
            .map_err(|error| invalid(format!("{path}: {error}")))?
    {
        report.reencoded_images += 1;
        raw = encoded;
    }
    let compressed = match group.compression {
        Compression::Stored => Vec::new(),
        Compression::Lz4 => lz4_flex::block::compress(&raw),
        Compression::Zstd => zstd::bulk::compress(&raw, group.compression_level())?,
    };
    let (compression, bytes) =
        if group.compression != Compression::Stored && compressed.len() < raw.len() {
            report.compressed_files += 1;
            (group.compression, &compressed)
        } else {
            (Compression::Stored, &raw)
        };
    let entry = Entry {
        offset: file.stream_position()?,
        stored_size: bytes.len() as u64,
        original_size: raw.len() as u64,
        compression,
        checksum: crc32fast::hash(&raw),
    };
    file.write_all(bytes)?;
    report.original_bytes += entry.original_size;
    Ok(entry)
}

fn finish_pack_file(file: &mut File, index: &Index, report: &mut PackReport) -> io::Result<()> {
    validate_addresses(&index.addresses, &index.files)?;
    let index_offset = file.stream_position()?;
    let bytes = serde_json::to_vec(index)?;
    if bytes.len() as u64 > MAX_INDEX_SIZE {
        return Err(invalid("资源包索引超过 16 MiB"));
    }
    file.write_all(&bytes)?;
    report.pack_bytes = file.stream_position()?;
    file.rewind()?;
    file.write_all(MAGIC)?;
    file.write_all(&index_offset.to_le_bytes())?;
    file.write_all(&(bytes.len() as u64).to_le_bytes())?;
    file.write_all(&crc32fast::hash(&bytes).to_le_bytes())?;
    file.sync_all()
}

/// 按文件独立压缩；无法缩小的 PNG/音频等原样保存。成功后原子替换输出包。
/// `images` 是已按目标平台解析好的图片处理配置；开启 `atlas` 的组先合页再入包。
pub fn build_pack(
    source: impl AsRef<Path>,
    group: &GroupConfig,
    output: impl AsRef<Path>,
    images: &ImageRule,
) -> io::Result<PackReport> {
    if group.atlas.is_some() && images.format == Some(ImageEncoding::Jpeg) {
        return Err(invalid("图集页需要透明通道，不能配置 JPEG 输出"));
    }
    // 图集页由合图直接写成 PNG，不经过逐文件编码。
    if group.atlas.is_some()
        && images
            .format
            .is_some_and(|f| f.native() || f == ImageEncoding::Basis)
    {
        return Err(invalid("图集页暂不支持 PTEX 或 basis 输出"));
    }
    let source = source.as_ref().canonicalize()?;
    let output = resolve_output(
        &source,
        output.as_ref(),
        "输出路径",
        "输出包必须位于源资源目录之外，且不能是符号链接",
    )?;
    let assets = partition_group_assets(group, images)?;
    let addresses = group
        .assets
        .iter()
        .filter_map(|asset| {
            asset
                .address
                .as_ref()
                .map(|address| (address.clone(), images.output_path(&asset.path)))
        })
        .collect();
    let mut index = Index {
        addresses,
        ..Default::default()
    };
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let temporary = output.with_extension(format!("pak-{}-{nonce}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        file.write_all(&[0; HEADER_SIZE as usize])?;
        let mut report = PackReport {
            files: 0,
            compressed_files: 0,
            reencoded_images: 0,
            atlas_sprites: 0,
            atlas: Vec::new(),
            source_bytes: 0,
            original_bytes: 0,
            pack_bytes: 0,
        };
        let PackedPages {
            pages,
            atlas_entries,
        } = pack_atlas_pages(&source, group, images, &assets, &mut index, &mut report)?;
        for path in assets
            .plain
            .iter()
            .cloned()
            .chain(pages.iter().map(|(path, _)| path.clone()))
        {
            let page_bytes = pages
                .iter()
                .find(|(name, _)| name == &path)
                .map(|(_, bytes)| bytes.as_slice());
            let entry = write_pack_entry(
                &mut file,
                &source,
                group,
                images,
                &path,
                page_bytes,
                &mut report,
            )?;
            index.files.insert(images.output_path(&path), entry);
        }
        finish_pack_file(&mut file, &index, &mut report)?;
        report.atlas = atlas_entries;
        Ok(report)
    })();
    drop(file);
    let result = result.and_then(|report| {
        fs::rename(&temporary, &output)?;
        Ok(report)
    });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
