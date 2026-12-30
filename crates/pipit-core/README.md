# pipit-core

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-core)

`pipit-core` supplies the arithmetic behind a fixed-step simulation without a scheduler or device dependency.

- Accumulate host time in integer credit at 60 Hz.
- Integrate fixed-point values while carrying fractional remainders.
- Decide when to submit work, clip uploads and transition a surface.

## Cargo.toml

```toml
[dependencies]
pipit-core = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — clock, fixed-point math and render budgets. |

## Convert nanoseconds to ticks

```rust
use pipit_core::clock;

let mut credit = clock::INITIAL_CREDIT;
let ticks = clock::accumulate(&mut credit, 50_000_000);
assert_eq!(ticks, 3);
for _ in 0..ticks {
    credit = clock::consume(credit).unwrap();
}
assert_eq!(credit, clock::INITIAL_CREDIT);
```

`accumulate` bounds the returned count, not the stored credit. Consume one step only after completing it. For a runner that also limits elapsed time, see [pipit-headless](https://docs.rs/pipit-headless).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
