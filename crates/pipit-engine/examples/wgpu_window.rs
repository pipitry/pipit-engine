//! SDL owns the window and audio stream, not the GPU.
use pipit_engine::{
    gpu::*,
    sdl::{
        audio::Pump,
        window::{Window, WindowHost},
    },
    wgpu::GraphicsDevice,
};

fn main() -> Result<(), Error> {
    if std::env::var("SDL_AUDIO_DRIVER").as_deref() != Ok("dummy") {
        return Err(Error::Graphics("set SDL_AUDIO_DRIVER=dummy"));
    }
    let audio = Pump::open()?;
    let mut window = Window::new("Pipit wgpu", [480, 270], false)?;
    let mut lease = window.native_surface()?;
    let host = lease.host();
    GraphicsDevice::with_surface(
        Default::default(),
        &host,
        WindowHost::drawable_size,
        |gpu, target| {
            let color = gpu.gpu_texture(TextureDesc {
                size: [480, 270],
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsage::Color,
                samples: SampleCount::One,
            })?;
            let presented = gpu.frame_and_present(target, color, |frame| {
                frame.attachment_pass(RenderTargets::new(
                    color,
                    LoadOp::Clear([0.06, 0.22, 0.31, 1.]),
                ))
            })??;
            println!(
                "graphics={} audio={} presented={presented}",
                gpu.driver(),
                audio.driver()?
            );
            gpu.release_texture(color)
        },
    )
}
