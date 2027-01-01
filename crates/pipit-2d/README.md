# pipit-2d

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-2d)

`pipit-2d` projects world coordinates into a viewport and batches sprites for a 2D renderer.

- Configure camera projection and pixel clipping independently.
- Keep layer and depth order while merging adjacent compatible draws.
- Reuse instance data and upload only the active prefix when it changes.

## Cargo.toml

```toml
[dependencies]
pipit-2d = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — CPU scene preparation in `native`, without SDL3. |
| `gpu` | `native::gpu::Submitter` for any `GpuDevice`; window submission requires `PresentDevice`. |
| `sdl` | Enable `gpu` and the existing `native::sdl::Submitter` alias via `pipit-sdl` with `gpu` and `window`. |

Keep each capture receipt. A fence can signal before host mapping finishes. Use `poll` until captures are ready or request a blocking poll.

## Prepare one tinted quad

```rust
use pipit_2d::native::*;

let size = [1280, 720];
let viewport = Viewport::full(size);
let area = Area { origin: [0., 0.], size: [640., 360.] };
let camera = Camera2d::new(size, viewport, area, [0., 0.], 1.,
                           LoadOp::Clear([0., 0., 0., 1.])).unwrap();
let mut scene = Scene2dBatcher::with_capacity(256);
let sprites = [Sprite2d {
    instance: QuadInstance { size: [32., 48.], radius: 4., ..Default::default() }
        .with_tint([1., 0.5, 0., 0.8]),
    ..Default::default()
}];
let frame = scene.prepare(&camera, &sprites).unwrap();
assert_eq!(frame.upload().unwrap().len(), 80);
```

The upload contains one 80-byte instance. Keep one batcher per persistent buffer and call `invalidate_upload()` after a lost or skipped upload. See [the rendering guide](https://github.com/pipitry/pipit-engine/blob/main/docs/rendering.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
