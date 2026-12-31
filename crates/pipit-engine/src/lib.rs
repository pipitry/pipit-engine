//! Pipit engine facade. Extensions and native device support are opt-in.
#![forbid(unsafe_code)]

pub use pipit_2d;
#[cfg(feature = "addressables")]
pub use pipit_addressables as addressables;
#[cfg(feature = "audio")]
pub use pipit_audio as audio;
pub use pipit_core;
#[cfg(feature = "ecs")]
pub use pipit_ecs as ecs;
#[cfg(feature = "flow")]
pub use pipit_flow as flow;
#[cfg(feature = "full")]
pub use pipit_full as full;
#[cfg(feature = "gpu")]
pub use pipit_gpu as gpu;
pub use pipit_headless as headless;
#[cfg(feature = "mod")]
pub use pipit_mod as r#mod;
#[cfg(feature = "particles")]
pub use pipit_particles as particles;
#[cfg(feature = "physics")]
pub use pipit_physics as physics;
#[cfg(feature = "playback")]
pub use pipit_playback as playback;
#[cfg(feature = "pshd")]
pub use pipit_pshd as pshd;
#[cfg(feature = "quickjs")]
pub use pipit_quickjs as quickjs;
#[cfg(feature = "save")]
pub use pipit_save as save;
pub use pipit_sdl as sdl;
#[cfg(feature = "ui")]
pub use pipit_ui as ui;
#[cfg(feature = "wgpu")]
pub use pipit_wgpu as wgpu;
#[cfg(feature = "window")]
pub use pipit_window as window;

pub mod prelude {
    pub use pipit_2d::native::*;
    pub use pipit_headless::{EngineRunner, WakeEvent, WakePolicy, ecs};
}
