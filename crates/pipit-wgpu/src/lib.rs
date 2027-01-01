#![deny(unsafe_code)]
#![doc = include_str!("../README.md")]

use backend::{Contents, Journal, Stream, Surface, Table};
pub use pipit_gpu::*;
use pshd::{Format, Kind, Layout, Payload, Stage};
use std::{num::NonZeroU64, rc::Rc};
use wgpu as w;

mod binding;
mod capabilities;
mod config;
mod device;
mod frame;
mod mipmap;
mod native;
mod offscreen;
mod pipeline;
mod present;
pub use present::{HostedTarget, WgpuTarget};
mod readback;
mod render;
mod shader;
mod transfer;
mod upload;

#[cfg(test)]
extern crate self as pipit_wgpu;
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

use binding::{GroupCache, Groups};
use capabilities::pixel;
pub use config::*;
pub use device::GraphicsDevice;
use device::Image;
pub use frame::Frame;
use frame::{Flight, Op};
use native::{Native, driver};
pub use offscreen::{Element, Kernel, Offscreen, Stats};
use pipeline::{Compute, Graphics, Pipelines};
use readback::Download;
use transfer::Copy;
