//! Fixed simulation passes and synchronous host wake decisions, with no device or clock I/O.
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod runner;
mod wake;

pub use pipit_core::clock;
pub use pipit_ecs as ecs;
pub use runner::{EngineRunner, Frame, RunError};
pub use wake::{DrawFeedback, WakeEvent, WakePolicy};
