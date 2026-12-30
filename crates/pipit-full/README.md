# pipit-full

Core simulation, ECS, shader packages and platform models. `sdl` enables SDL3
graphics, compute, windows and playback; `native` enables `sdl`. Devices must
be created on the main thread. No font library is linked.

Drive a fixed step without constructing a window or loading a device library:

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

Run `cargo run --locked -p pipit-full --example client` with or without
`--features native`. MITNC-1.0.
