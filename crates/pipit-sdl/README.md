# pipit-sdl

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-sdl)

`pipit-sdl` separates device-independent graphics, input and audio state from optional SDL3 calls.

- Model passes, resource bindings and compute dispatches before submission.
- Reduce window events into surface and input state.
- Mix borrowed stereo samples and apply queue backpressure.

## Cargo.toml

```toml
[dependencies]
pipit-sdl = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — data models and CPU mixing; no SDL3 link. |
| `gpu` | SDL3 GPU graphics, compute and readback. |
| `audio` | SDL3 playback streams. |
| `window` | Native windows, event polling and scoped raw-window-handle 0.6 views (no SDL GPU). |
| `full` | `gpu`, `audio` and `window` together. |

## Graphics contracts

The [shared GPU contracts](https://docs.rs/pipit-gpu) remain available through
this crate's original paths. With `gpu`, `GraphicsDevice` implements `GpuDevice`;
adding `window` also enables `PresentDevice` for a claimed window. The original
branded SDL resource and render pass methods remain available on `Frame`.

With just `window`, call `Window::native_surface` on the main thread. The lease
exclusively borrows the window. Its `host()` proxy also supports polling, resize
and IME during a shared renderer loan. Use `drawable_size()` for physical pixels;
zero means suspended or hidden. On Android, discard the rendering target and
renew the lease on native window replacement. The lease retains the old window
allocation, not a guarantee that the old surface can still present.

## Mix into memory without a device

```rust
use pipit_sdl::audio::{BLOCK, Mixer, Volume};
let pcm = [[0.25, -0.25]; 4];
let mut mixer = Mixer::<2>::default();
let id = mixer.play(&pcm, 1, Volume::UNITY, true).unwrap();
mixer.set_paused(id, false).unwrap();
let mut block = [[0.; 2]; BLOCK];
assert_eq!(mixer.mix(&mut block), 3);
assert_eq!(mixer.live(), 0);
```

The offset and return value count stereo frames, not bytes. The four-frame clip starts at offset one, so the final block has three valid frames.

See [native setup and device lifetimes](https://github.com/pipitry/pipit-engine/blob/main/docs/native.md), [rendering](https://github.com/pipitry/pipit-engine/blob/main/docs/rendering.md) and [audio queues](https://github.com/pipitry/pipit-engine/blob/main/docs/audio.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
