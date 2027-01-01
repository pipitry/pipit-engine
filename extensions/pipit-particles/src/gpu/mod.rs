//! Native particle drawing. Preserve emission order, including across blend
//! changes. Only the first run applies the caller's clear operation.
use crate::{
    ParticleFrame, ParticleGpuInstance, ParticleSeed, ParticleTexture,
    ballistic::{CurveSample, Params},
    format::MAX_PARTICLES,
};
use pipit_gpu::*;
mod renderer;
mod shaders;
pub use renderer::{Renderer, View};
pub use shaders::{BallisticShaders, Shaders};
