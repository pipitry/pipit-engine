//! Compatibility path for SDL graphics sessions.
pub type Submitter<'g, 'id, 'p> =
    super::gpu::Submitter<'g, 'p, pipit_sdl::graphics::GraphicsDevice<'id>>;
