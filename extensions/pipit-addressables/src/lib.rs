//! XML 分组目录 + 多个 LZ4/Zstd 包；原生块读取无需特性，离线编码独立启用。
//! 路径兼容入口 `open(path)` 自动选择 [`DefaultSource`]；桌面显式注入用
//! [`FsSource::new`] 指定发布根，再给 `open_with_source` 传相对键。
#![cfg_attr(not(feature = "build"), forbid(unsafe_code))]

#[cfg(any(feature = "build", feature = "pack"))]
pub mod atlas;
#[cfg(feature = "build")]
pub mod basis;
#[cfg(any(feature = "build", feature = "pack"))]
pub mod build;
pub mod catalog;
pub mod config;
pub mod decoder;
pub mod native_block;
#[path = "geometry.rs"]
pub mod native_geometry;

pub use native_geometry as geometry;

#[cfg(any(feature = "build", feature = "pack"))]
pub mod images;
pub mod pack;
pub mod readiness;
pub mod store;

mod cache;
mod native;

mod storage;

pub use native::{NativeAddressables, NativeImage, RgbaPage};

pub use storage::{AssetReadSource, DefaultSource, DynSource, FsSource, PackSource};
