//! 与游戏内容、ECS 实体及素材加载无关的版本化 SQLite 存档插件。
//!
//! 宿主在完整帧边界捕获文档；一次 `SaveStore::commit` 可同时原子更新多个 scope 与文档。
//! 两代快照回退、墓碑拦截与未来版本拒绝遵循经过 Kani 形式化验证的
//! [`save_protocol`] 状态机。

#![forbid(unsafe_code)]
#![cfg_attr(feature = "storage", doc = include_str!("../README.md"))]

pub mod save_protocol;

#[cfg(feature = "storage")]
mod storage;
#[cfg(feature = "storage")]
pub use storage::*;
