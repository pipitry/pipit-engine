# pipit-headless

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-headless)

`pipit-headless` drives a world and its serial schedule from timestamps supplied by your host.

- Run bounded batches of fixed ticks without reading a system clock.
- Choose continuous, reactive, sleeping or occluded behavior per poll.
- Return an absolute wake deadline; the host decides how to wait.

## Cargo.toml

```toml
[dependencies]
pipit-headless = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — runner, wake policy, clock and ECS re-exports. |

## Advance without drawing

```rust
use pipit_headless::{clock, ecs::Schedule, EngineRunner, WakeEvent, WakePolicy};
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

Use one monotonic epoch. A system error halts the runner without rolling back earlier writes. [Timing and recovery](https://github.com/pipitry/pipit-engine/blob/main/docs/simulation.md) describes how to resume.

## Host boundaries

The draw callback must report actual submission feedback, not a Boolean:

```compile_fail,E0308
use pipit_headless::{EngineRunner, WakeEvent, WakePolicy, ecs::Schedule};
use std::time::Duration;
let schedule = Schedule::<_, (), ()>::new([0]).unwrap();
let mut runner = EngineRunner::new(Duration::ZERO, (), schedule);
runner.advance(Duration::ZERO, WakePolicy::Continuous, WakeEvent::Idle, |_| true).unwrap();
```

Read the computed deadline with `next_wake()`; it is not a host setting:

```compile_fail,E0616
fn override_deadline(mut frame: pipit_headless::Frame) {
    frame.next_wake = None;
}
```

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
