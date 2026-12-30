//! 一个目录连接多个 group 包；只在首次请求该组资源时打开对应 pak 索引。

use crate::{
    DefaultSource, PackSource,
    cache::{Slot, cached},
    config::{Platform, parse_xml, read_xml, valid_group_name},
    geometry::{URect, UVec2},
    pack::{Addresses, PackIndex, invalid, valid_path, validate_file_paths},
    storage,
};

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogAsset {
    #[serde(rename = "@path")]
    pub path: String,
    #[serde(rename = "@address", default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

/// 图集页：包内 PNG 与像素尺寸，尺寸用于校验子图区域和构建运行时布局。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogPage {
    #[serde(rename = "@path")]
    pub path: String,
    #[serde(rename = "@width")]
    pub width: u32,
    #[serde(rename = "@height")]
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogSprite {
    #[serde(rename = "@address")]
    pub address: String,
    #[serde(rename = "@page")]
    pub page: String,
    #[serde(rename = "@x")]
    pub x: u32,
    #[serde(rename = "@y")]
    pub y: u32,
    #[serde(rename = "@width")]
    pub width: u32,
    #[serde(rename = "@height")]
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogGroup {
    #[serde(rename = "@name")]
    pub name: String,
    #[serde(rename = "@pak")]
    pub pak: String,
    #[serde(rename = "page", default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<CatalogPage>,
    #[serde(rename = "sprite", default, skip_serializing_if = "Vec::is_empty")]
    pub sprites: Vec<CatalogSprite>,
    #[serde(rename = "asset", default)]
    pub assets: Vec<CatalogAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename = "catalog", deny_unknown_fields)]
pub(crate) struct CatalogDocument {
    #[serde(rename = "@version")]
    pub version: u32,
    #[serde(rename = "@platform")]
    pub platform: Platform,
    #[serde(rename = "group", default)]
    pub groups: Vec<CatalogGroup>,
}

/// 运行时可见的图集组：页清单和每个地址的页内像素区域。
#[derive(Debug, Clone)]
pub struct AtlasPage {
    pub path: String,
    pub size: UVec2,
}

#[derive(Debug, Clone, Copy)]
pub struct AtlasSprite {
    /// 页在 `GroupAtlas::pages` 中的下标。
    pub page: usize,
    pub rect: URect,
}

#[derive(Debug, Clone, Default)]
pub struct GroupAtlas {
    pub pages: Vec<AtlasPage>,
    pub sprites: BTreeMap<String, AtlasSprite>,
}

impl GroupAtlas {
    pub(crate) fn page_index(&self, path: &str) -> Option<usize> {
        self.pages
            .binary_search_by(|p| p.path.as_str().cmp(path))
            .ok()
    }

    fn parse(
        pages: Vec<CatalogPage>,
        sprites: Vec<CatalogSprite>,
        files: &BTreeSet<String>,
        addresses: &Addresses,
    ) -> io::Result<Self> {
        let mut atlas = Self::default();
        for page in pages {
            if page.width == 0 || page.height == 0 || !files.contains(&page.path) {
                return Err(invalid(format!("目录图集页无效: {}", page.path)));
            }
            atlas.pages.push(AtlasPage {
                path: page.path,
                size: UVec2::new(page.width, page.height),
            });
        }
        // 保持按页路径排序的稳定下标，不为每个子图线性扫描所有页。
        atlas.pages.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        if atlas
            .pages
            .windows(2)
            .any(|pair| pair[0].path == pair[1].path)
        {
            return Err(invalid("目录图集页重复"));
        }
        for sprite in sprites {
            let page = atlas
                .page_index(&sprite.page)
                .ok_or_else(|| invalid(format!("目录子图页不存在: {}", sprite.page)))?;
            let size = atlas.pages[page].size;
            let x = sprite
                .x
                .checked_add(sprite.width)
                .ok_or_else(|| invalid("子图横坐标溢出"))?;
            let y = sprite
                .y
                .checked_add(sprite.height)
                .ok_or_else(|| invalid("子图纵坐标溢出"))?;
            if sprite.width == 0
                || sprite.height == 0
                || x > size.x
                || y > size.y
                || addresses.get(&sprite.address) != Some(&sprite.page)
            {
                return Err(invalid(format!(
                    "目录子图区域或地址无效: {}",
                    sprite.address
                )));
            }
            let rect = URect::new(sprite.x, sprite.y, x, y);
            if atlas
                .sprites
                .insert(sprite.address, AtlasSprite { page, rect })
                .is_some()
            {
                return Err(invalid("目录子图地址重复"));
            }
        }
        Ok(atlas)
    }
}

struct Group {
    path: PathBuf,
    files: BTreeSet<String>,
    addresses: Addresses,
    atlas: GroupAtlas,
    pack: Slot<PackIndex>,
}

impl Group {
    fn pack(&self, source: &impl PackSource) -> io::Result<Arc<PackIndex>> {
        cached(&self.pack, || {
            let pack = PackIndex::open(source.open_cursor(&self.path)?)?;
            if !pack.entries().keys().eq(self.files.iter()) || pack.addresses() != &self.addresses {
                return Err(invalid(format!(
                    "pak 与目录中的文件/地址不一致: {}",
                    self.path.display()
                )));
            }
            Ok(Arc::new(pack))
        })
    }
}

/// 运行时目录。平台在构建时已经筛选，不会在运行时读取未入选资源。
pub struct AssetCatalog<S = DefaultSource> {
    source: S,
    platform: Platform,
    addresses: Addresses,
    files: BTreeMap<String, String>,
    groups: BTreeMap<String, Group>,
}

impl AssetCatalog {
    /// 用 [`DefaultSource`] 解析兼容路径。桌面显式选择根目录请用
    /// [`crate::FsSource::new`] 和 [`Self::open_with_source`]。
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_path(DefaultSource, &storage::resolve(path.as_ref())?)
    }
}

impl<S: PackSource> AssetCatalog<S> {
    /// 在同一只读源内解析相对键。组包必须位于 XML 旁，不回退到文件系统。
    /// 首次读取某组时持有该组索引锁；源和游标不得同步重入该链，见 [`crate::AssetReadSource`]。
    ///
    /// ```no_run
    /// use pipit_addressables::{FsSource, catalog::AssetCatalog};
    /// let catalog = AssetCatalog::open_with_source(FsSource::new("release")?, "packs/catalog.xml")?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn open_with_source(source: S, path: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_path(source, storage::relative(path.as_ref())?)
    }

    fn from_path(source: S, path: &Path) -> io::Result<Self> {
        let document: CatalogDocument =
            parse_xml(&read_xml(source.open_cursor(path)?)?, b"catalog")?;
        if document.version != 1 {
            return Err(invalid("不支持的目录版本"));
        }
        let root = path.parent().ok_or_else(|| invalid("目录路径缺少父目录"))?;
        let mut catalog = Self {
            source,
            platform: document.platform,
            addresses: Addresses::new(),
            files: BTreeMap::new(),
            groups: BTreeMap::new(),
        };
        for entry in document.groups {
            if !valid_group_name(&entry.name)
                || catalog.groups.contains_key(&entry.name)
                || !valid_path(&entry.pak)
                || entry.pak.contains('/')
                || !(entry.pak.ends_with(".pak") || entry.pak.ends_with(".pack"))
                || entry.assets.is_empty()
            {
                return Err(invalid(format!("目录 group 无效或重复: {}", entry.name)));
            }
            let mut group = Group {
                path: storage::sibling(root, &entry.pak),
                files: BTreeSet::new(),
                addresses: Addresses::new(),
                atlas: GroupAtlas::default(),
                pack: Slot::default(),
            };
            for asset in entry.assets {
                if !valid_path(&asset.path) {
                    return Err(invalid("目录中的资源路径无效"));
                }
                if let Some(owner) = catalog.files.insert(asset.path.clone(), entry.name.clone())
                    && owner != entry.name
                {
                    return Err(invalid(format!("资源跨 group 重复: {}", asset.path)));
                }
                if let Some(address) = asset.address {
                    if !valid_path(&address)
                        || asset.path.ends_with(".meta")
                        || catalog
                            .addresses
                            .insert(address.clone(), asset.path.clone())
                            .is_some()
                    {
                        return Err(invalid(format!("目录地址无效或重复: {address}")));
                    }
                    group.addresses.insert(address, asset.path.clone());
                }
                group.files.insert(asset.path);
            }
            group.atlas =
                GroupAtlas::parse(entry.pages, entry.sprites, &group.files, &group.addresses)?;
            catalog.groups.insert(entry.name, group);
        }
        validate_file_paths(&catalog.files)?;
        Ok(catalog)
    }

    pub fn platform(&self) -> Platform {
        self.platform
    }
    pub fn addresses(&self) -> &Addresses {
        &self.addresses
    }
    /// 将逻辑地址解析为包内路径。别名和同页子图共享路径。
    pub fn resolve(&self, address: &str) -> io::Result<&str> {
        self.addresses
            .get(address)
            .map(String::as_str)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("未注册资源地址: {address}"),
                )
            })
    }

    /// 按物理路径查询图集页，包括未绑定子图区域的整页别名。
    pub fn is_atlas_page(&self, path: &str) -> io::Result<bool> {
        Ok(self.file_atlas(path)?.page_index(path).is_some())
    }

    /// 按地址读取页与区域，不打开 pak。普通文件返回 `None`，未知地址返回错误。
    pub fn sprite(&self, address: &str) -> io::Result<Option<(&AtlasPage, AtlasSprite)>> {
        let path = self.resolve(address)?;
        let atlas = self.file_atlas(path)?;
        Ok(atlas
            .sprites
            .get(address)
            .map(|sprite| (&atlas.pages[sprite.page], *sprite)))
    }

    /// 包内真实路径到 group 名称，用于诊断和离线工具。
    pub fn files(&self) -> &BTreeMap<String, String> {
        &self.files
    }
    pub fn group_names(&self) -> impl Iterator<Item = &str> {
        self.groups.keys().map(String::as_str)
    }

    pub fn group_pack_path(&self, name: &str) -> io::Result<&Path> {
        Ok(self.group(name)?.path.as_path())
    }

    /// 图集组的页清单与地址区域；未开启合图集的组返回错误。
    pub fn atlas(&self, name: &str) -> io::Result<&GroupAtlas> {
        let atlas = &self.group(name)?.atlas;
        if atlas.pages.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("group 未开启合图集: {name}"),
            ));
        }
        Ok(atlas)
    }

    fn group(&self, name: &str) -> io::Result<&Group> {
        self.groups
            .get(name)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("未知 group: {name}")))
    }

    fn file_group(&self, path: &str) -> io::Result<&Group> {
        self.files
            .get(path)
            .and_then(|name| self.groups.get(name))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("Path not found: {path}"))
            })
    }

    pub(crate) fn file_atlas(&self, path: &str) -> io::Result<&GroupAtlas> {
        Ok(&self.file_group(path)?.atlas)
    }

    /// 按包内路径同步读取并校验；只缓存索引，不保留文件内容。
    pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        let group = self.file_group(path)?;
        group
            .pack(&self.source)?
            .read(&self.source, &group.path, path)
    }
}
