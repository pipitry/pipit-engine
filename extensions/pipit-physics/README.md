# pipit-physics

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-physics)

`pipit-physics` advances 2D bodies in Q12.20 fixed-point units on a 60 Hz simulation clock.

- Carry fractional displacement across steps.
- Test fast motion with swept axis-aligned bounding boxes.
- Run a world directly or register a physics system in a schedule.

## Cargo.toml

```toml
[dependencies]
pipit-physics = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — fixed-point math, collision queries and ECS integration. |

## Simulate one second

```rust
use pipit_physics::{FixedMotion, FixedVelocity, PhysicsWorld, Vec2, step_physics};

let mut world = PhysicsWorld::default();
world.bodies.spawn((FixedMotion::default(), FixedVelocity::linear(Vec2::X)));
step_physics(&mut world, 60);
assert_eq!(world.clock.step(), 60);
```

Use either `step_physics` for explicit replay or `physics_tick` once per schedule pass. Running both for the same tick advances the world twice.

See [simulation and replay](https://github.com/pipitry/pipit-engine/blob/main/docs/simulation.md) for clock and ordering rules.

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
