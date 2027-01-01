//! Compatibility exports for SDL graphics sessions.
use crate::{ParticleTexture, gpu};
pub use gpu::{BallisticShaders, Renderer, View};
use pipit_sdl::{
    Error,
    graphics::{GraphicsDevice, Program},
};

/// SDL callback compatibility; backend-independent code can use [gpu::Shaders].
pub struct Shaders<'a>(gpu::Shaders<'a>);

impl<'a> Shaders<'a> {
    pub fn parse(vertex: &'a [u8], fragment: &'a [u8]) -> Result<Self, Error> {
        gpu::Shaders::parse(vertex, fragment).map(Self)
    }
    pub fn program(&self) -> Program<'_> {
        self.0.program()
    }
    pub fn with_renderer<'id, R>(
        &self,
        gpu: &mut GraphicsDevice<'id>,
        textures: &[ParticleTexture],
        capacity: usize,
        run: impl FnOnce(&mut GraphicsDevice<'id>, &mut Renderer<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.0.with_renderer(gpu, textures, capacity, run)
    }
}
