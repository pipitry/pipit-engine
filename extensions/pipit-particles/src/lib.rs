//! Validated particle assets, deterministic simulation and backend-neutral GPU instances.
#![doc = include_str!("../README.md")]

pub mod ballistic;
mod batch;
mod color;
mod format;

#[cfg(feature = "gpu")]
pub mod gpu;
pub mod schema;
#[cfg(feature = "sdl")]
pub mod sdl;
mod simulation;

pub use batch::{ParticleBatch, ParticleBatchEmitter, ParticleFrame, ParticleGpuInstance};
pub use color::ColorLut;
pub use format::{ParticleEffect, ParticleTexture, validate};

pub use schema::{BlendMode, EffectDescription, Emitter, Initializer, SeededPreset, SpawnShape};
pub use simulation::{
    EmitterState, InstanceState, ParticleGeometry, ParticleSeed, Simulation, evaluate,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticleClockId {
    Game,
    Preview,
}

#[derive(Default)]
pub struct ParticleClocks {
    pub game_dt: f32,
    pub preview_dt: f32,
}

impl ParticleClocks {
    pub fn delta(&self, id: ParticleClockId) -> f32 {
        match id {
            ParticleClockId::Game => self.game_dt,
            ParticleClockId::Preview => self.preview_dt,
        }
    }
}
