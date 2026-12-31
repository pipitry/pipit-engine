# pipit-gpu

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-gpu)

Use the same validated drawing and compute commands on different graphics devices.
This crate contains no native bindings and never opens a window or a device.
Its only dependency is [pipit-pshd](https://docs.rs/pipit-pshd).

## Cargo.toml

```toml
[dependencies]
pipit-gpu = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — all contracts and validation, without a driver. |

## Clear a color attachment

```rust
use pipit_gpu::{Error, GpuDevice, GpuFrame, GpuTextureId, LoadOp, Receipt, RenderTargets};

fn clear<G: GpuDevice>(device: &mut G, image: GpuTextureId) -> Result<Receipt, Error> {
    let load = LoadOp::Clear([0.0, 0.0, 0.0, 1.0]);
    device.frame(|frame| frame.attachment_pass(RenderTargets::new(image, load)))
}
```

Create the image on the same device with color usage and one sample.
Keep the program borrowed until its pipeline is released. Use the device identity
when caching handles across calls; handles cannot be reused after release.

A receipt reports submission, not completion. Use `map_readback_wait` to wait for
both the GPU and the mapping, or poll with `map_readback`. Presentation is a
separate capability: a failed presentation need not discard the recorded scene.

See [shader layouts](https://github.com/pipitry/pipit-engine/blob/main/docs/shaders.md)
and the [SDL backend](https://docs.rs/pipit-sdl).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
