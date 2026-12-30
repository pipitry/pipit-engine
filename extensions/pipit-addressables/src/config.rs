//! 平台和 XML 校验共用；构建配置由 pack 或 build feature 提供。

#[cfg(any(feature = "build", feature = "pack"))]
mod build;
#[cfg(any(feature = "build", feature = "pack"))]
pub use build::*;

use crate::pack::invalid;
use quick_xml::{Reader, events::Event};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read},
    str::FromStr,
};

const MAX_XML_SIZE: usize = 16 * 1024 * 1024;

/// 单边像素上限，与常见 GPU 纹理上限一致。
pub const MAX_IMAGE_SIZE: u32 = 16384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Windows,
    Macos,
    Linux,
    Android,
    Ios,
    Web,
}

impl FromStr for Platform {
    type Err = io::Error;
    fn from_str(value: &str) -> io::Result<Self> {
        match value {
            "windows" => Ok(Self::Windows),
            "macos" => Ok(Self::Macos),
            "linux" => Ok(Self::Linux),
            "android" => Ok(Self::Android),
            "ios" => Ok(Self::Ios),
            "web" => Ok(Self::Web),
            _ => Err(invalid(format!(
                "未知目标平台: {value}；支持 windows,macos,linux,android,ios,web"
            ))),
        }
    }
}

pub(crate) fn valid_group_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

pub(crate) fn read_xml(reader: impl Read) -> io::Result<String> {
    let mut xml = String::new();
    reader
        .take(MAX_XML_SIZE as u64 + 1)
        .read_to_string(&mut xml)?;
    if xml.len() > MAX_XML_SIZE {
        return Err(invalid("XML 超过 16 MiB"));
    }
    Ok(xml)
}

pub(crate) fn parse_xml<T: DeserializeOwned>(xml: &str, expected_root: &[u8]) -> io::Result<T> {
    if xml.len() > MAX_XML_SIZE {
        return Err(invalid("XML 超过 16 MiB"));
    }
    // Serde 不检查根标签；额外校验单根文档并拒绝 DTD。
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut depth = 0_u32;
    let mut roots = 0;
    loop {
        match reader
            .read_event()
            .map_err(|error| invalid(error.to_string()))?
        {
            Event::Start(tag) if depth == 0 => {
                roots += 1;
                if roots != 1 || tag.name().as_ref() != expected_root {
                    return Err(invalid("XML 根标签不正确或存在多个根节点"));
                }
                depth += 1;
            }
            Event::Start(_) => depth += 1,
            Event::End(_) => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| invalid("XML 结束标签无效"))?
            }
            Event::DocType(_) => return Err(invalid("XML 配置不支持 DTD")),
            Event::Text(text) if depth == 0 && !text.iter().all(u8::is_ascii_whitespace) => {
                return Err(invalid("XML 根节点之外存在文本"));
            }
            Event::CData(_) | Event::GeneralRef(_) if depth == 0 => {
                return Err(invalid("XML 根节点之外存在数据"));
            }
            Event::Eof => break,
            _ => (),
        }
    }
    if roots != 1 || depth != 0 {
        return Err(invalid("XML 文档不完整"));
    }
    quick_xml::de::from_str(xml).map_err(|error| invalid(error.to_string()))
}
