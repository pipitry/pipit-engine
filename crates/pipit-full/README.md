# pipit-full

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-full)

`pipit-full` brings the core simulation and device APIs into one namespace for hosts that do not need extensions.

- Drive an ECS schedule with `headless` and the core clock.
- Read shader packages through `pshd`.
- Access `audio`, `graphics` and `window` without opening devices on import.

## Cargo.toml

```toml
[dependencies]
pipit-full = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — simulation, shader and device models. |
| `gpu` | Export the device-independent `gpu` contracts. |
| `wgpu` | Add the `wgpu` backend alongside the shared contracts. |
| `wgpu-native` | Enable `wgpu` plus SDL window and audio without enabling SDL GPU. |
| `sdl` | Enable `pipit-sdl/full` for GPU, audio and windows. |
| `native` | Alias for `sdl`. |

## Run one second of simulation

```rust
use pipit_full::{core::clock, ecs::Schedule, headless::{EngineRunner, WakeEvent, WakePolicy}};
use std::time::Duration;

let mut steps = Schedule::<_, u32, &'static str>::new(["update"]).unwrap();
steps.add_system("update", "count", |count| {
    *count += 1;
    Ok(())
}).unwrap();
let mut runner = EngineRunner::new(Duration::ZERO, 0, steps);
for ms in (10..=1000).step_by(10) {
    runner.advance(Duration::from_millis(ms), WakePolicy::Reactive, WakeEvent::Idle, |_| {
        panic!("idle simulation requested a draw")
    }).unwrap();
}
assert_eq!(u64::from(*runner.world()), u64::from(clock::HZ));
```

For optional UI, physics or asset management, start with [pipit-engine](https://docs.rs/pipit-engine). The `native` flag here does not include a font library.

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
