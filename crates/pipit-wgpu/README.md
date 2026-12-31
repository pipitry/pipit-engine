# pipit-wgpu

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-wgpu)

Offscreen graphics and compute through native Metal, Vulkan and Direct3D 12 adapters.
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
| `default` | `[]` — native offscreen graphics and compute. |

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
Use DeviceIdentity when keeping resource handles across sessions.

See [shader layouts](https://github.com/pipitry/pipit-engine/blob/main/docs/shaders.md)
and the [SDL backend](https://docs.rs/pipit-sdl).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
