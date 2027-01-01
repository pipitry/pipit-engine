# pipit-particles

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-particles)

`pipit-particles` simulates seeded 2D effects and produces batches for a host renderer.

- Validate typed emitter descriptions and embedded PNG textures.
- Advance gameplay and preview effects on separate clocks.
- Emit instanced quads or expose ballistic seeds for GPU evaluation.

## Cargo.toml

```toml
[dependencies]
pipit-particles = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — asset validation, simulation, color tables and batch generation. |
| `gpu` | Generic renderer and independent instance and ballistic shader contracts. |
| `sdl` | Adds the SDL3 compatibility path to `gpu` via `pipit-sdl/gpu`. |

## Preview an effect while gameplay is paused

```rust
use pipit_particles::{ParticleClockId, ParticleClocks};

let clocks = ParticleClocks { game_dt: 0.0, preview_dt: 1.0 / 60.0 };
assert_eq!(clocks.delta(ParticleClockId::Game), 0.0);
assert!(clocks.delta(ParticleClockId::Preview) > 0.0);
```

Pass the selected delta and anchor to `Simulation::advance`, or let `ParticleBatchEmitter::emit_instances` advance its own simulation. Do not step the same instance twice.

See [particle assets and the GPU layout](https://github.com/pipitry/pipit-engine/blob/main/docs/particles.md) for a full example.

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
