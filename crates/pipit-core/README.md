# pipit-core

Dependency-free production primitives for [Pipit](../pipit-engine/). This crate has no
ECS, renderer, filesystem or window host. Higher layers own all I/O and scheduling.

| Module | Contract |
| --- | --- |
| `clock` | 60 Hz frame credit, substeps and bounded catch-up |
| `fixed` | Q12.20 arithmetic, signed integration carries and rational contacts |
| `render_budget` | Bounded buffer ranges and render lifecycle decisions |

Use `pipit_engine::pipit_core` from an application or depend on this crate directly
from a pure simulation. Run `cargo test --locked -p pipit-core` for host tests.
The [contribution guide](../../AGENTS.md) explains the separate Kani
checks and witness counts. Those proofs concern the modeled contracts, not a
particular GPU driver or database implementation.

Licensed under [MITNC-1.0](LICENSE).
