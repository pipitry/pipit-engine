# Pipit Engine

English | [简体中文](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md)

[![crates.io](https://img.shields.io/crates/v/pipit-engine.svg)](https://crates.io/crates/pipit-engine)
[![docs.rs](https://docs.rs/pipit-engine/badge.svg)](https://docs.rs/pipit-engine)
[![CI](https://github.com/pipitry/pipit-engine/actions/workflows/ci.yml/badge.svg)](https://github.com/pipitry/pipit-engine/actions/workflows/ci.yml)
[![License: MITNC-1.0](https://img.shields.io/badge/license-MITNC--1.0-blue.svg)](LICENSE)

## What is Pipit?

Pipit is a lightweight 2D game engine in Rust. Its deterministic simulation runs
without a window. When you need graphics or sound, the same host can drive
SDL3 GPU or wgpu, with SDL windows and audio available independently.
Kani formally verifies selected core invariants and the dependency rules that separate the core, extensions and facade.

## Key Highlights

- **Control the clock.** Supply timestamps to a 60 Hz schedule. Run the same game logic in a client, a replay or a headless test.
- **Prepare frames in Rust.** Batch sprites, clip UI and mix PCM without a device. Compile shaders offline and submit through a shared graphics contract.
- **Build a game UI.** Combine declarative templates, CSS-like styles, retained controls and a glyph atlas.
- **Choose your extensions.** Add fixed-point physics, particles or saves independently. Package ES modules for QuickJS and control which services mods can use.

## Architecture

Read the arrows as “provides APIs to”. The facade can also use the core directly.
Core crates never depend on extensions. The CLI is an offline tool, not a runtime dependency.

```mermaid
flowchart LR
    C["Core · 12 crates"] --> E["Extensions · 10 crates"]
    E --> F["Facade · pipit-engine"]
    C --> F
    C -->|pipit-pshd| T["CLI · pipit-shaderc"]
```

| Layer | Crate | Responsibility |
| --- | --- | --- |
| Facade | [pipit-engine](https://crates.io/crates/pipit-engine) | One import with feature-gated modules |
| Core | [pipit-core](https://crates.io/crates/pipit-core) | Clock, fixed-point math and render budgets |
| Core | [pipit-ecs](https://crates.io/crates/pipit-ecs) | Typed component tables, worlds and schedules |
| Core | [pipit-headless](https://crates.io/crates/pipit-headless) | Fixed-step runner and wake deadlines |
| Core | [pipit-pshd](https://crates.io/crates/pipit-pshd) | Validated shader package reader |
| Core | [pipit-wgpu](https://crates.io/crates/pipit-wgpu) | Offscreen graphics, compute and hosted presentation through wgpu |
| Core | [pipit-gpu](https://crates.io/crates/pipit-gpu) | Safe graphics and compute contracts shared by backends |
| Core | [pipit-sdl](https://crates.io/crates/pipit-sdl) | SDL3 GPU, compute, windows and audio streams |
| Core | [pipit-window](https://crates.io/crates/pipit-window) | Input snapshots, focus and window policy |
| Core | [pipit-2d](https://crates.io/crates/pipit-2d) | Cameras, transforms and sprite batches |
| Core | [pipit-flow](https://crates.io/crates/pipit-flow) | Typed flows and ordered event dispatch |
| Core | [pipit-playback](https://crates.io/crates/pipit-playback) | Animation events and snapshots |
| Core | [pipit-full](https://crates.io/crates/pipit-full) | Core simulation and device APIs in one crate |
| Extension | [pipit-ui](https://crates.io/crates/pipit-ui) | Retained controls, layout and text rendering |
| Extension | [pipit-css](https://crates.io/crates/pipit-css) | Game CSS parser and cascade |
| Extension | [pipit-ui-macros](https://crates.io/crates/pipit-ui-macros) | Compile-time UI templates |
| Extension | [pipit-addressables](https://crates.io/crates/pipit-addressables) | Asset catalogs, atlases and packs |
| Extension | [pipit-audio](https://crates.io/crates/pipit-audio) | PCM mixing, buses and playback control |
| Extension | [pipit-particles](https://crates.io/crates/pipit-particles) | Seeded simulation and particle batches |
| Extension | [pipit-physics](https://crates.io/crates/pipit-physics) | Fixed-point motion and swept AABB tests |
| Extension | [pipit-save](https://crates.io/crates/pipit-save) | Versioned documents and optional SQLite storage |
| Extension | [pipit-quickjs](https://crates.io/crates/pipit-quickjs) | ES module bundles and opt-in JavaScript runtimes |
| Extension | [pipit-mod](https://crates.io/crates/pipit-mod) | Mod ordering, registries and service permissions |
| CLI | [pipit-shaderc](https://crates.io/crates/pipit-shaderc) | Offline Slang compilation and package checks |

## Quick Start

Add the facade to your game's `Cargo.toml`. Before 0.1 is published, use a path to
`crates/pipit-engine` in a local checkout instead of a registry version.

```toml
[dependencies]
pipit-engine = "0.1"
```

In `src/main.rs`, advance a counter by three ticks in 50 ms without requesting a draw:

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

Run `cargo run`. For a smaller headless program, depend directly on `pipit-core = "0.1"`
for timing or `pipit-ecs = "0.1"` for tables and schedules. Choose `pipit-headless`
if you want the runner as well.

## Feature Flags

`default = []`. Neither group enables native devices. With the `mod` feature,
use the raw identifier `pipit_engine::r#mod`.

| Feature | Effect |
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

For JavaScript execution, SQLite or SDL3_ttf, enable `pipit-quickjs/runtime`,
`pipit-save/storage` or `pipit-ui/ttf` on a direct dependency.

## Native Requirements & Local Setup

The default build and offscreen `wgpu` need no SDL libraries. Install SDL3 for
`native` or [the `wgpu-native` window example](crates/pipit-engine/examples/wgpu_window.rs).
Select `native,wgpu` to compile both renderers. Only `pipit-ui/ttf` also needs SDL3_ttf.

For a checkout, install rustup and a C/C++ compiler, then run
[`./scripts/setup.sh`](scripts/setup.sh) or [`./scripts/setup.ps1`](scripts/setup.ps1).
Both use the pinned toolchain. See [native setup](docs/native.md) and the
[developer guides](docs/README.md).

## External Pull Requests / Contributing

**We are not accepting external pull requests at this stage.**

Please use [GitHub Issues](https://github.com/pipitry/pipit-engine/issues) for bug reports, questions and suggestions.
See [CONTRIBUTING.md](CONTRIBUTING.md) for the details to include.

## License

Pipit uses the [**MITNC-1.0 (MIT + NO CLAUDE License)**](LICENSE).
This is a custom source-available license, not an OSI-approved open source license.
