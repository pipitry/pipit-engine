#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub use pipit_core as core;
pub use pipit_headless as headless;
pub use pipit_headless::ecs;
pub use pipit_pshd as pshd;
pub use pipit_sdl as sdl;
pub use pipit_sdl::{audio, graphics, window};
