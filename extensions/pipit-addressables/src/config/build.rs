//! XML 构建配置；先验证语法，再按目标平台选择资源。

use super::{Platform, parse_xml, read_xml, valid_group_name};
use crate::{
    AssetReadSource, DefaultSource,
    images::ImageRule,
    pack::{Compression, invalid, valid_path},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io, path::Path};

fn all_platforms() -> String {
    "*".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetConfig {
    #[serde(rename = "@path")]
    pub path: String,
    #[serde(rename = "@address", default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(rename = "@platforms", default = "all_platforms")]
    pub platforms: String,
}

impl AssetConfig {
    pub fn included_on(&self, platform: Platform) -> io::Result<bool> {
        if self.platforms == "*" {
            return Ok(true);
        }
        let mut selected = false;
        for name in self.platforms.split(',') {
            selected |= name.trim().parse::<Platform>()? == platform;
        }
        Ok(selected)
    }

    pub(crate) fn validate(&self) -> io::Result<()> {
        if !valid_path(&self.path)
            || self
                .address
                .as_ref()
                .is_some_and(|address| !valid_path(address) || self.path.ends_with(".meta"))
        {
            return Err(invalid(format!("资源路径或地址无效: {}", self.path)));
        }
        // 即使此资源不属于当前目标，也检查拼写；实际文件只在入选后读取。
        self.included_on(Platform::Macos)?;
        Ok(())
    }
}

/// group 内开启合图集：带地址的 PNG 合成 2 的幂页，其余文件原样入包。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtlasRule {
    /// 页边长上限；必须是 2 的幂。
    #[serde(rename = "@max-size", default = "default_atlas_size")]
    pub max_size: u32,
    /// 子图周围向外复制的边缘像素数，防止滤波串色。
    #[serde(rename = "@padding", default = "default_atlas_padding")]
    pub padding: u32,
}

fn default_atlas_size() -> u32 {
    2048
}

fn default_atlas_padding() -> u32 {
    2
}

impl AtlasRule {
    pub(crate) fn validate(&self, scope: &str) -> io::Result<()> {
        if self.max_size < 64
            || self.max_size > crate::images::MAX_IMAGE_SIZE
            || self.max_size & (self.max_size - 1) != 0
            || self.padding > 16
        {
            return Err(invalid(format!(
                "{scope} 的 atlas 需要 max-size 为 2 的幂（64..={}）且 padding 在 0..=16",
                crate::images::MAX_IMAGE_SIZE
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupConfig {
    #[serde(rename = "@name")]
    pub name: String,
    #[serde(rename = "@compression")]
    pub compression: Compression,
    #[serde(rename = "@level", default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i32>,
    /// 覆写根配置的图片处理；同样支持全平台默认加分平台覆写。
    #[serde(rename = "image", default)]
    pub images: Vec<ImageRule>,
    /// 开启后本组带地址的 PNG 合入图集页，源文件不再单独入包。
    #[serde(rename = "atlas", default, skip_serializing_if = "Option::is_none")]
    pub atlas: Option<AtlasRule>,
    #[serde(rename = "asset", default)]
    pub assets: Vec<AssetConfig>,
}

impl GroupConfig {
    pub fn compression_level(&self) -> i32 {
        self.level.unwrap_or(9)
    }

    /// 合图组的 PNG 只贡献子图像素，包内通过图集页和区域访问。
    pub fn is_atlas_source(&self, path: &str) -> bool {
        self.atlas.is_some() && crate::images::is_png(path)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename = "addressables", deny_unknown_fields)]
pub struct BuildConfig {
    #[serde(rename = "@version")]
    pub version: u32,
    /// 全平台默认的图片处理，可按平台覆写；group 内的同名配置再覆写一层。
    #[serde(rename = "image", default)]
    pub images: Vec<ImageRule>,
    #[serde(rename = "group", default)]
    pub groups: Vec<GroupConfig>,
}

impl BuildConfig {
    pub fn from_xml(xml: &str) -> io::Result<Self> {
        let config: Self = parse_xml(xml, b"addressables")?;
        config.validate()?;
        Ok(config)
    }

    pub fn read(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = crate::storage::resolve(path.as_ref())?;
        Self::from_xml(&read_xml(DefaultSource.open(&path)?)?)
    }

    pub(crate) fn validate(&self) -> io::Result<()> {
        if self.version != 1 || self.groups.is_empty() {
            return Err(invalid("配置需要 version=1 且至少有一个 group"));
        }
        validate_image_rules("根配置", &self.images)?;
        let mut names = BTreeSet::new();
        for group in &self.groups {
            if !valid_group_name(&group.name)
                || !names.insert(&group.name)
                || group.assets.is_empty()
            {
                return Err(invalid(format!(
                    "group 名称无效、重复或未配置资源: {}",
                    group.name
                )));
            }
            if (group.compression == Compression::Zstd
                && !(1..=19).contains(&group.compression_level()))
                || (group.compression != Compression::Zstd && group.level.is_some())
            {
                return Err(invalid(format!(
                    "group {} 的 level 只适用于 zstd，范围为 1..19",
                    group.name
                )));
            }
            validate_image_rules(&format!("group {}", group.name), &group.images)?;
            if let Some(atlas) = &group.atlas {
                atlas.validate(&format!("group {}", group.name))?;
            }
            for asset in &group.assets {
                asset.validate()?;
            }
        }
        Ok(())
    }

    /// 根配置的全平台默认、根配置的平台覆写、group 默认、group 平台覆写依次合并；
    /// 每一层只覆盖自己写明的字段。
    pub fn image_rule(&self, group: &GroupConfig, platform: Platform) -> ImageRule {
        let mut resolved = ImageRule::default();
        for rules in [&self.images, &group.images] {
            for scope in [None, Some(platform)] {
                for rule in rules.iter().filter(|rule| rule.platform == scope) {
                    resolved.merge(rule);
                }
            }
        }
        use crate::images::ImageEncoding::*;
        if resolved.format == Some(Native) {
            resolved.format = Some(match platform {
                Platform::Android | Platform::Ios => Astc4x4,
                Platform::Windows | Platform::Linux | Platform::Macos => Bc7,
                Platform::Web => Rgba8,
            });
        }
        resolved
    }

    pub(crate) fn select(&self, platform: Platform) -> io::Result<Vec<GroupConfig>> {
        self.validate()?;
        let mut selected = Vec::new();
        for group in &self.groups {
            let mut group = group.clone();
            for asset in std::mem::take(&mut group.assets) {
                if asset.included_on(platform)? {
                    group.assets.push(asset);
                }
            }
            if !group.assets.is_empty() {
                selected.push(group);
            }
        }
        Ok(selected)
    }
}

/// 同一作用域内全平台默认和每个平台各自最多一条，避免出现无法判定的覆写顺序。
fn validate_image_rules(scope: &str, rules: &[ImageRule]) -> io::Result<()> {
    let mut platforms = Vec::with_capacity(rules.len());
    for rule in rules {
        rule.validate(scope)?;
        if platforms.contains(&rule.platform) {
            return Err(invalid(format!("{scope} 的 image 配置重复限定同一平台")));
        }
        platforms.push(rule.platform);
    }
    Ok(())
}
