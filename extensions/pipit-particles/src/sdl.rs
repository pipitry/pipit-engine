//! Compatibility exports for SDL graphics sessions.
use crate::{ParticleFrame, ParticleTexture, gpu};
pub use gpu::{BallisticShaders, View};
use pipit_sdl::{
    Error, Receipt,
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
        self.0
            .with_owned_renderer(gpu, textures, capacity, |gpu, inner| {
                run(gpu, &mut Renderer(inner))
            })
    }
}

/// SDL's concrete parameter preserves reborrows and deref coercions.
pub struct Renderer<'p>(gpu::Renderer<'p>);

impl Renderer<'_> {
    pub fn submit(
        &mut self,
        gpu: &mut GraphicsDevice<'_>,
        frame: &ParticleFrame<'_>,
        view: View,
    ) -> Result<Receipt, Error> {
        self.0.submit(gpu, frame, view)
    }
}
