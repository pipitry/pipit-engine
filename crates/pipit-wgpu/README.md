# pipit-wgpu

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-wgpu)

Offscreen graphics, compute and window presentation through native Metal, Vulkan and Direct3D 12 adapters.
The backend implements the [pipit-gpu](https://docs.rs/pipit-gpu) device contracts.
It never opens a window or an audio device.

## Cargo.toml


```toml
[dependencies]
pipit-wgpu = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — native graphics, compute and hosted presentation. |

## Clear an offscreen image

```rust,no_run
use pipit_wgpu::{DeviceConfig, GraphicsDevice, GpuDevice, GpuFrame, LoadOp,
    RenderTargets, SampleCount, TextureDesc, TextureFormat, TextureUsage, Error};

fn main() -> Result<(), Error> {
    GraphicsDevice::with_config(DeviceConfig::default(), |device| {
        let image = device.gpu_texture(TextureDesc {
            size: [37, 29], format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage::Color, samples: SampleCount::One,
        })?;
        let _ = device.frame(|f| f.attachment_pass(RenderTargets::new(
            image, LoadOp::Clear([0.0, 0.0, 0.0, 1.0]),
        )))?;
        let mut pixels = vec![0; 37 * 29 * 4];
        device.read_texture(image, &mut pixels)?;
        Ok(())
    })
}
```

ShaderPolicy selects WGSL, portable SPIR-V or an ordered preference for both.
A rejected WGSL module aborts pipeline creation. Programs retain their independent
host ABI. Uploads and draws execute in callback order and are discarded together
when recording fails. A submission receipt does not imply GPU completion.

Reserve readback metadata before recording, then poll with map_readback or wait
with map_readback_wait. Images are returned as tightly packed rows.
`transfer.max_bytes` bounds uploads and synchronous reads, not reserved
asynchronous captures. `DeviceConfig::staging` caps physical upload buffers
per flight (including the aligned baseline and uniforms) and readback buffers
across the device, including 256-byte row pitches. Release readback handles
when finished; cancelled copies remain charged until the owning flight retires.
An Offscreen map callback failure consumes that result and returns an error;
subsequent results remain in FIFO order.
Use DeviceIdentity when keeping resource handles across sessions.

See [shader layouts](https://github.com/pipitry/pipit-engine/blob/main/docs/shaders.md)
and the [SDL backend](https://docs.rs/pipit-sdl).

## Main-thread presentation

The host owns the window. For SDL, enable only `pipit-sdl/window` and keep the
lease outside the device callback. The two backends do not depend on each other.

```rust,ignore
use pipit_sdl::window::{Window, WindowHost};
use pipit_wgpu::*;

fn show(window: &mut Window) -> Result<(), Error> {
    let mut lease = window.native_surface()?;
    let host = lease.host();
    GraphicsDevice::with_surface(DeviceConfig::default(), &host, WindowHost::drawable_size, |d, t| {
        while t.host().poll()?.is_some() {}
        let img = d.gpu_texture(TextureDesc {
            size: [320, 180], format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage::Color, samples: SampleCount::One,
        })?;
        let shown = d.frame_and_present(t, img, |f| f.attachment_pass(
            RenderTargets::new(img, LoadOp::Clear([0.2, 0.4, 0.6, 1.0])),
        ))??;
        if !shown { /* retry after the host wakes */ }
        Ok(())
    })
}
```

The physical size callback returns zero when hidden or suspended. Only SDR
RGBA8/BGRA8 UNORM and sRGB attachments with automatic color space are supported.
The source holds display-encoded bytes. An outer error aborts the frame; an inner
error leaves the recorded scene and captures submitted. Use `present_texture` to
retry without recording again. Drop the target and renew the Android lease after
native window replacement. Run `python3 scripts/surface-smoke.py` from the source
checkout to exercise the real main-thread path without enabling SDL GPU.

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
