#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub use pipit_core as core;
#[cfg(feature = "gpu")]
pub use pipit_gpu as gpu;
pub use pipit_headless as headless;
pub use pipit_headless::ecs;
pub use pipit_pshd as pshd;
pub use pipit_sdl as sdl;
pub use pipit_sdl::{audio, graphics, window};
#[cfg(feature = "wgpu")]
pub use pipit_wgpu as wgpu;
