#![cfg(feature = "sdl")]
use pipit_gpu::{DeviceIdentity, GpuDevice};
use pipit_particles::{
    ParticleFrame, ParticleTexture,
    sdl::{Renderer, Shaders, View},
};
use pipit_sdl::{
    Error, Receipt,
    graphics::{DeviceId, GraphicsDevice},
};
use std::cell::{Ref, RefMut};

#[test]
fn concrete_renderer_signatures_and_deref_coercions() {
    fn downstream<'id>(
        shaders: &Shaders<'_>,
        gpu: &mut GraphicsDevice<'id>,
        textures: &[ParticleTexture],
        frame: &ParticleFrame<'_>,
        view: View,
    ) -> Result<(), Error> {
        shaders.with_renderer::<()>(
            gpu,
            textures,
            8,
            |mut gpu: &mut GraphicsDevice<'id>, renderer| {
                let id: DeviceId = gpu.identity();
                id.check(&gpu)?;
                let _ = renderer.submit(&mut gpu, frame, view)?;
                Ok(())
            },
        )
    }
    fn borrowed<'p>(
        renderer: &mut Renderer<'p>,
        mut gpu: RefMut<'_, GraphicsDevice<'_>>,
        frame: &ParticleFrame<'_>,
        view: View,
    ) -> Result<Receipt, Error> {
        let _: fn(
            &mut Renderer<'p>,
            &mut GraphicsDevice<'_>,
            &ParticleFrame<'_>,
            View,
        ) -> Result<Receipt, Error> = Renderer::submit;
        gpu.identity().check(&gpu)?;
        renderer.submit(&mut gpu, frame, view)
    }
    let _ = (downstream, borrowed);
}

#[test]
fn sdl_identity_and_generic_identity_interoperate() {
    let _: fn(&DeviceId, &GraphicsDevice<'_>) -> Result<(), Error> = DeviceId::check;
    fn generic<G: GpuDevice>(gpu: &G) -> pipit_gpu::DeviceId {
        DeviceIdentity::identity(gpu)
    }
    fn borrowed(gpu: Ref<'_, GraphicsDevice<'_>>) -> Result<(), Error> {
        let id = gpu.identity();
        id.check(&gpu)?;
        let shared: &pipit_gpu::DeviceId = &id;
        let dynamic: &dyn DeviceIdentity = &*gpu;
        shared.check(dynamic)?;
        let shared: pipit_gpu::DeviceId = id.into();
        shared.check(&*gpu)?;
        DeviceId::from(generic(&*gpu)).check(&gpu)
    }
    let _ = borrowed;
}
