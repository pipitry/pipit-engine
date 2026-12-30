# pipit-mod

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-mod)

`pipit-mod` gives game hosts a deterministic loading order and an explicit permissions model for mods.

- Resolve version ranges and compare load-order digests before replay.
- Register namespaced resources and freeze the registry before runtime.
- Expose bounded services through host-provided script instances.

## Cargo.toml

```toml
[dependencies]
pipit-mod = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — manifests, registries, archives and script contracts; no VM. |

## Validate the owner of a resource

```rust
use pipit_mod::{ResourceId, TagId};

let wind = ResourceId::parse("weather:effects/wind").unwrap();
assert_eq!(wind.owner(), "weather");
assert!(ResourceId::parse("wind").is_err());
assert!(TagId::parse("#weather:outdoor").is_ok());
```

Use `pipit_engine::r#mod` when importing through the facade’s `mod` feature. A valid name is not authorization: check the owner’s grants for each operation.

See [mod loading and script isolation](https://github.com/pipitry/pipit-engine/blob/main/docs/state.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
