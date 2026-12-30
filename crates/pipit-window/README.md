# pipit-window

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-window)

`pipit-window` translates window state and focus into host update policy.

- Track logical and pixel dimensions independently.
- Reduce mouse, touch and lifecycle events without a device.
- Poll SDL3 events on the main thread when a native window is needed.

## Cargo.toml

```toml
[dependencies]
pipit-window = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — input reduction, clocks and window policy. |
| `sdl` | Native window and event pump via `pipit-sdl/window`. |

## Choose a mode on focus changes

```rust
use pipit_window::{UpdateMode, WindowHostSettings};
use std::time::Duration;

let policy = WindowHostSettings::game();
assert_eq!(policy.mode(true), UpdateMode::Continuous);
assert_eq!(policy.mode(false),
           UpdateMode::ReactiveLowPower(Duration::from_millis(16)));
```

A policy does not sleep or poll on your behalf. Keep the event pump on the main thread and refresh window metrics after a resize. See [platform integration](https://github.com/pipitry/pipit-engine/blob/main/docs/native.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
