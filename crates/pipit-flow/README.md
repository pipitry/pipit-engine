# pipit-flow

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-flow)

`pipit-flow` routes events through typed rules and runs resumable flows under a host-defined work limit.

- Match the current state or use a wildcard route.
- Apply transitions in declaration order so later rules see earlier writes.
- Share a step budget across nested calls and snapshot the runner.

## Cargo.toml

```toml
[dependencies]
pipit-flow = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — typed flows, serializable state and dispatch. |

## Spend one step on a transition

```rust
use pipit_flow::{Budget, Route, State, dispatch};

let routes = [Route { from: Some(0), to: Some(1) }];
let mut state = State::default();
let mut budget = Budget::new(1);
dispatch(&routes, &mut state, &mut budget,
    |route| Some(*route), |_, _| Ok::<_, &'static str>(true)).unwrap();
assert_eq!(state.current(), 1);
assert!(budget.spend().is_err());
```

A rejected guard still costs a step. An error stops dispatch without undoing earlier changes. Dispatch against a tentative copy if a group of updates must be atomic.

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
