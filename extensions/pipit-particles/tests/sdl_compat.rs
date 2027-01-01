#![cfg(feature = "sdl")]
use pipit_particles::{ParticleTexture, sdl::Shaders};
use pipit_sdl::{Error, graphics::GraphicsDevice};

#[test]
fn single_type_argument_on_sdl_renderer() {
    fn downstream<'id>(
        shaders: &Shaders<'_>,
        gpu: &mut GraphicsDevice<'id>,
        textures: &[ParticleTexture],
    ) -> Result<(), Error> {
        shaders.with_renderer::<()>(gpu, textures, 8, |_: &mut GraphicsDevice<'id>, _| Ok(()))
    }
    let _ = downstream;
}
