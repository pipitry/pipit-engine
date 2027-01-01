# pipit-engine

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-engine)

Use Pipit’s 2D engine from one dependency, starting with a simulation that needs no window.

- Run a serial schedule at 60 Hz using timestamps from your host.
- Prepare sprites on the CPU; choose SDL3 GPU or wgpu for native rendering.
- Add only the UI, audio, scripting or gameplay modules your game uses.

## Cargo.toml

```toml
[dependencies]
pipit-engine = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — `pipit_core`, `headless`, `pipit_2d` and `sdl` models; no extensions or native linking. |
| `full-core` | Enables `flow`, `ecs`, `window`, `playback`, `pshd` and `full`. |
| `full-extensions` | Enables `ui`, `audio`, `physics`, `particles`, `save`, `addressables`, `quickjs` and `mod`. |
| `gpu` | Exports `pipit_gpu` and enables the generic 2D submitter, plus GPU APIs in selected `ui`, `particles` and `full` modules. No driver. |
| `wgpu` | Adds `pipit_wgpu` for native rendering and compute. No SDL linking. |
| `wgpu-native` | Adds SDL window and audio to `wgpu`, not SDL GPU. Forwards to selected `window`, `audio` and `full` modules. |
| `native` | Enables `gpu`, `pipit-sdl/full` and `pipit-2d/sdl`; forwards SDL support to `window`, `full`, `ui`, `audio` and `particles` only if selected. |
| `flow` | Typed flows and event routing. |
| `ecs` | Direct `ecs` re-export (also available via `headless::ecs`). |
| `window` | Window state and input policy. |
| `playback` | Animation events and snapshots. |
| `pshd` | Shader package reader. |
| `full` | Core integration via `pipit-full`, not all extensions. |
| `ui` | Retained UI, CSS and template macros. |
| `audio` | PCM mixing and playback control. |
| `physics` | Fixed-point motion and collisions. |
| `particles` | Particle simulation and batching. |
| `save` | Save protocol, not SQLite storage. |
| `addressables` | Asset catalogs and pack reading. |
| `quickjs` | Module bundle types, not the JavaScript VM. |
| `mod` | Mod contracts at `pipit_engine::r#mod`. |
| `ui-sdl` | `ui` plus SDL GPU submission. |
| `audio-sdl` | `audio` plus SDL audio output. |
| `particles-sdl` | `particles` plus SDL GPU rendering. |

Use `native,wgpu` for both graphics backends in one binary. `wgpu-native` alone does not select any extension. See [the window example](https://github.com/pipitry/pipit-engine/blob/main/crates/pipit-engine/examples/wgpu_window.rs).

## Count three ticks in 50 ms

```rust
use pipit_engine::headless::{clock, ecs::Schedule, EngineRunner, WakeEvent, WakePolicy};
use std::time::Duration;

fn main() {
    let mut schedule = Schedule::<_, u32, ()>::new(["update"]).unwrap();
    schedule.add_system("update", "count", |score| {
        *score += 1;
        Ok(())
    }).unwrap();

    let mut game = EngineRunner::new(Duration::ZERO, 0, schedule);
    let frame = game.advance(
        clock::elapsed(3), WakePolicy::Reactive, WakeEvent::Idle, |_| unreachable!(),
    ).unwrap();
    assert_eq!((frame.ticks(), *game.world()), (3, 3));
}
```

`default = []`. The host owns the event loop. A reactive, idle poll advances the schedule without asking for a draw.

For a VM, SQLite or font rasterization, enable `runtime` on `pipit-quickjs`, `storage` on `pipit-save` or `ttf` on `pipit-ui` directly. See the [integration guide](https://github.com/pipitry/pipit-engine/blob/main/docs/README.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
