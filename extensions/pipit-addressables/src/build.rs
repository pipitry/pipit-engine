//! 先按平台筛选，再生成一个 group 一个 pak，最后发布统一 XML 目录。

use crate::{
    catalog::{
        AssetCatalog, CatalogAsset, CatalogDocument, CatalogGroup, CatalogPage, CatalogSprite,
    },
    config::{AssetConfig, BuildConfig, GroupConfig, Platform},
    images::ImageRule,
    pack::{self, PackReport, invalid, resolve_output},
    storage::source_file,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BuildOptions {
    /// 忽略已有构建缓存，成功后仍更新缓存；不改变运行时产物格式。
    pub rebuild: bool,
}

#[derive(Debug)]
pub struct GroupReport {
    pub name: String,
    pub pak: PathBuf,
    /// 为 true 时跳过了本组的合图、图片重编码和压缩，stats 是复用产物的统计。
    pub reused: bool,
    pub stats: PackReport,
}

#[derive(Debug)]
pub struct BuildReport {
    pub catalog: PathBuf,
    pub catalog_bytes: u64,
    pub groups: Vec<GroupReport>,
}

struct Staging(PathBuf);
impl Staging {
    fn new(parent: &Path) -> io::Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let path = parent.join(format!(".build-{}-{nonce}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 离线缓存按输出绝对路径隔离，始终留在当前工作目录的 target 中，不进入发行目录。
pub fn cache_directory(output: impl AsRef<Path>) -> io::Result<PathBuf> {
    let output = std::path::absolute(output)?;
    let key = blake3::hash(output.as_os_str().as_encoded_bytes());
    Ok(Path::new("target/addressables-cache").join(key.to_hex().as_str()))
}

#[derive(Default, Serialize, Deserialize)]
struct BuildCache {
    tool: String,
    groups: BTreeMap<String, CachedGroup>,
}

#[derive(Serialize, Deserialize)]
struct CachedGroup {
    input: String,
    pack_hash: String,
    stats: PackReport,
}

fn pack_filename(group: &str, hash: &str) -> String {
    format!("{group}-{hash}.pak")
}

fn is_pack_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit())
}

fn file_hash(path: &Path) -> io::Result<String> {
    let mut hasher = blake3::Hasher::new();
    let mut file = File::open(path)?;
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn group_hash(
    source: &Path,
    group: &GroupConfig,
    images: &ImageRule,
    platform: Platform,
) -> io::Result<String> {
    // 只散列当前平台实际生效的配置；未选中的资源不读取。
    let assets: Vec<_> = group.assets.iter().map(|a| (&a.path, &a.address)).collect();
    let mut hasher = blake3::Hasher::new();
    hasher.update(pack::MAGIC);
    hasher.update(&serde_json::to_vec(&(
        platform,
        &group.name,
        group.compression,
        group.compression_level(),
        group.atlas,
        images,
        assets,
    ))?);
    let paths: BTreeSet<_> = group.assets.iter().map(|asset| &asset.path).collect();
    for path in paths {
        let file = source_file(source, path)?;
        if fs::metadata(&file)?.len() > pack::MAX_ASSET_SIZE {
            return Err(invalid(format!("资源超过 512 MiB: {path}")));
        }
        hasher.update(file_hash(&file)?.as_bytes());
    }
    Ok(hasher.finalize().to_hex().to_string())
}

impl BuildCache {
    fn read(path: &Path) -> Option<Self> {
        if path.is_symlink() {
            return None;
        }
        let mut bytes = Vec::new();
        File::open(path)
            .ok()?
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > 16 * 1024 * 1024 {
            return None;
        }
        let (checksum, payload) = bytes.split_at_checked(32)?;
        if checksum != blake3::hash(payload).as_bytes() {
            return None;
        }
        serde_json::from_slice(payload).ok()
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        if path.is_symlink() {
            return Err(invalid("构建缓存不能是符号链接"));
        }
        let parent = path.parent().ok_or_else(|| invalid("缓存路径缺少父目录"))?;
        fs::create_dir_all(parent)?;
        // 输出可能在另一文件系统；缓存暂存与缓存目标同目录，保证 rename 可原子发布。
        let staging = Staging::new(parent)?;
        let payload = serde_json::to_vec(self)?;
        let temporary = staging.0.join("build-cache");
        let mut file = File::create(&temporary)?;
        file.write_all(blake3::hash(&payload).as_bytes())?;
        file.write_all(&payload)?;
        file.sync_all()?;
        drop(file);
        fs::rename(temporary, path)
    }
}

fn prepare_groups(
    source: &Path,
    config: &BuildConfig,
    platform: Platform,
) -> io::Result<Vec<GroupConfig>> {
    let mut groups = config.select(platform)?;
    let mut files = BTreeMap::new();
    let mut addresses = BTreeSet::new();
    for group in &mut groups {
        let mut included: BTreeSet<_> = group
            .assets
            .iter()
            .map(|asset| asset.path.clone())
            .collect();
        let mut metadata = Vec::new();
        for asset in &group.assets {
            source_file(source, &asset.path)?;
            // 图集组的 PNG 不单独入包，其 .meta 也不跟随。
            if !asset.path.ends_with(".meta") && !group.is_atlas_source(&asset.path) {
                let meta = format!("{}.meta", asset.path);
                match fs::symlink_metadata(source.join(&meta)) {
                    Ok(_) => {
                        source_file(source, &meta)?;
                        if included.insert(meta.clone()) {
                            metadata.push(AssetConfig {
                                path: meta,
                                address: None,
                                platforms: "*".into(),
                            });
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error),
                }
            }
        }
        group.assets.extend(metadata);
        group
            .assets
            .sort_by(|a, b| (&a.path, &a.address).cmp(&(&b.path, &b.address)));
        for asset in &group.assets {
            if let Some(owner) = files.insert(asset.path.clone(), group.name.clone())
                && owner != group.name
            {
                return Err(invalid(format!(
                    "目标平台上的文件跨 group 重复: {}；共享依赖应只放在一个组",
                    asset.path
                )));
            }
            if let Some(address) = &asset.address
                && !addresses.insert(address.clone())
            {
                return Err(invalid(format!("目标平台上的地址重复: {address}")));
            }
        }
    }
    groups.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(groups)
}

fn previous_pack_paths(catalog_path: &Path) -> io::Result<Vec<PathBuf>> {
    if !catalog_path.exists() {
        return Ok(Vec::new());
    }
    let catalog = AssetCatalog::open(catalog_path)?;
    let mut paths = Vec::new();
    for name in catalog.group_names() {
        let path = catalog.group_pack_path(name)?;
        // 只清理上一版目录记录的构建产物，保留输出目录中的其他文件。
        let file = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| invalid("无效的包文件名"))?;
        if let Some((group, hash)) = file.strip_suffix(".pak").and_then(|s| s.rsplit_once('-'))
            && group == name
            && is_pack_hash(hash)
        {
            paths.push(path.to_owned());
        }
    }
    Ok(paths)
}

fn build_catalog_group(
    group: &GroupConfig,
    filename: String,
    images: &ImageRule,
    stats: &PackReport,
) -> CatalogGroup {
    // 图集地址指向页文件；目录与 pak 索引保持同一映射。
    let atlas_pages: BTreeMap<&str, &str> = stats
        .atlas
        .iter()
        .map(|entry| (entry.address.as_str(), entry.page.as_str()))
        .collect();
    let mut pages: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    for entry in &stats.atlas {
        pages.insert(entry.page.as_str(), (entry.page_width, entry.page_height));
    }
    let entry_path = |asset: &AssetConfig| {
        asset
            .address
            .as_deref()
            .and_then(|address| atlas_pages.get(address).copied())
            .map(str::to_owned)
            .unwrap_or_else(|| images.output_path(&asset.path))
    };
    CatalogGroup {
        name: group.name.clone(),
        pak: filename,
        pages: pages
            .into_iter()
            .map(|(path, (width, height))| CatalogPage {
                path: path.into(),
                width,
                height,
            })
            .collect(),
        sprites: stats
            .atlas
            .iter()
            .map(|entry| CatalogSprite {
                address: entry.address.clone(),
                page: entry.page.clone(),
                x: entry.x,
                y: entry.y,
                width: entry.width,
                height: entry.height,
            })
            .collect(),
        assets: group
            .assets
            .iter()
            .map(|asset| CatalogAsset {
                path: entry_path(asset),
                address: asset.address.clone(),
            })
            .collect(),
    }
}

fn build_or_reuse_group(
    source: &Path,
    output: &Path,
    staging: &Path,
    group: &GroupConfig,
    images: &ImageRule,
    platform: Platform,
    cached: &mut BuildCache,
) -> io::Result<(CatalogGroup, GroupReport, CachedGroup)> {
    let input = group_hash(source, group, images, platform)?;
    let hit = cached.groups.remove(&group.name).and_then(|entry| {
        if entry.input != input || !is_pack_hash(&entry.pack_hash) {
            return None;
        }
        let filename = pack_filename(&group.name, &entry.pack_hash);
        let pak = output.join(&filename);
        (!pak.is_symlink() && file_hash(&pak).is_ok_and(|hash| hash == entry.pack_hash))
            .then_some((entry, filename, pak))
    });
    let reused = hit.is_some();
    let (entry, filename, pak) = if let Some(hit) = hit {
        hit
    } else {
        let temporary = staging.join(format!("{}.pak", group.name));
        let stats = pack::build_pack(source, group, &temporary, images)?;
        let pack_hash = file_hash(&temporary)?;
        let filename = pack_filename(&group.name, &pack_hash);
        fs::rename(&temporary, staging.join(&filename))?;
        let pak = output.join(&filename);
        (
            CachedGroup {
                input,
                pack_hash,
                stats,
            },
            filename,
            pak,
        )
    };
    let catalog_group = build_catalog_group(group, filename, images, &entry.stats);
    let group_report = GroupReport {
        name: group.name.clone(),
        pak,
        reused,
        stats: entry.stats.clone(),
    };
    Ok((catalog_group, group_report, entry))
}

fn publish_catalog(
    document: &CatalogDocument,
    staging: &Path,
    report: &mut BuildReport,
    next_cache: &BuildCache,
    cache_path: &Path,
    previous: &[PathBuf],
) -> io::Result<()> {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let mut serializer = quick_xml::se::Serializer::new(&mut xml);
    serializer.indent(' ', 2);
    serde::Serialize::serialize(document, serializer).map_err(io::Error::other)?;
    xml.push('\n');
    report.catalog_bytes = xml.len() as u64;
    let staged_catalog = staging.join("catalog.xml");
    fs::write(&staged_catalog, &xml)?;
    // 转码和合图后的最终路径也必须满足运行时目录的约束，之后才能发布。
    AssetCatalog::open(&staged_catalog)?;
    File::open(&staged_catalog)?.sync_all()?;
    // 内容哈希命名确保新组包不会覆盖旧目录所引用的版本；目录最后原子替换。
    for group in &report.groups {
        if !group.reused {
            let file = group
                .pak
                .file_name()
                .ok_or_else(|| invalid("包路径缺少文件名"))?;
            fs::rename(staging.join(file), &group.pak)?;
        }
    }
    if fs::read(&report.catalog).ok().as_deref() != Some(xml.as_bytes()) {
        fs::rename(staged_catalog, &report.catalog)?;
    }
    // 缓存不是发布产物；损坏/丢失只影响下次命中，写入失败不把成功发布说成失败。
    if let Err(error) = next_cache.write(cache_path) {
        eprintln!(
            "构建已发布，但增量缓存未保存 {}: {error}",
            cache_path.display()
        );
    }
    for path in previous {
        if !report.groups.iter().any(|group| group.pak == *path) {
            match fs::remove_file(path) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => {
                    return Err(io::Error::other(format!(
                        "新目录已发布，但旧 pak 清理失败 {}: {error}",
                        path.display()
                    )));
                }
            }
        }
    }
    Ok(())
}

/// 按组增量构建；未匹配目标平台的文件不读取，也不写进目录。
pub fn build_catalog(
    source: impl AsRef<Path>,
    config: &BuildConfig,
    output: impl AsRef<Path>,
    platform: Platform,
) -> io::Result<BuildReport> {
    build_catalog_with_options(source, config, output, platform, BuildOptions::default())
}

/// 与 `build_catalog` 使用同一发布流程，可强制重建以校验增量产物。
pub fn build_catalog_with_options(
    source: impl AsRef<Path>,
    config: &BuildConfig,
    output: impl AsRef<Path>,
    platform: Platform,
    options: BuildOptions,
) -> io::Result<BuildReport> {
    let cache_path = cache_directory(output.as_ref())?.join("groups.cache");
    let source = source.as_ref().canonicalize()?;
    let output = resolve_output(
        &source,
        output.as_ref(),
        "输出目录",
        "构建输出必须在资源目录之外，且不能是符号链接",
    )?;
    let groups = prepare_groups(&source, config, platform)?;
    // 二进制包含打包实现及已链接的依赖；代码/编码器升级也必须失效，不能只看 crate 版本。
    let tool = file_hash(&std::env::current_exe()?)?;
    let mut cached = if options.rebuild {
        BuildCache::default()
    } else {
        BuildCache::read(&cache_path)
            .filter(|cache| cache.tool == tool)
            .unwrap_or_default()
    };
    let mut next_cache = BuildCache {
        tool,
        ..Default::default()
    };
    let catalog_path = output.join("catalog.xml");
    let previous = previous_pack_paths(&catalog_path)?;
    fs::create_dir_all(&output)?;
    let staging = Staging::new(&output)?;
    let mut document = CatalogDocument {
        version: 1,
        platform,
        groups: Vec::new(),
    };
    let mut report = BuildReport {
        catalog: catalog_path,
        catalog_bytes: 0,
        groups: Vec::new(),
    };
    for group in groups {
        let images = config.image_rule(&group, platform);
        let (catalog_group, group_report, entry) = build_or_reuse_group(
            &source,
            &output,
            &staging.0,
            &group,
            &images,
            platform,
            &mut cached,
        )?;
        document.groups.push(catalog_group);
        report.groups.push(group_report);
        next_cache.groups.insert(group.name, entry);
    }
    publish_catalog(
        &document,
        &staging.0,
        &mut report,
        &next_cache,
        &cache_path,
        &previous,
    )?;
    Ok(report)
}
