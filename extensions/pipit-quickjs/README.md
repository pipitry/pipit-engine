# pipit-quickjs

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-quickjs)

`pipit-quickjs` separates ES module packaging from script execution so build tools and games can choose different dependencies.

- Collect static imports into a deterministic PJS1 source bundle.
- Mount virtual modules and register only the host calls a script needs.
- Limit memory, stack depth and execution in each runtime.

## Cargo.toml

```toml
[dependencies]
pipit-quickjs = { version = "0.1", features = ["runtime"] }
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — bundle records, limits and caller-supplied checksum verification. |
| `checksum` | Built-in BLAKE3 verification, without a VM. |
| `build` | `checksum` plus offline compilation and module graph collection. |
| `runtime` | `checksum` plus a single-threaded QuickJS runtime. |
| `serde` | `runtime` plus JSON-based value conversion. |

## Call a virtual module

```rust
use pipit_quickjs::{JsRuntime, SandboxLimits, Value};

let mut vm = JsRuntime::new(SandboxLimits::default()).unwrap();
vm.mount_module("mod:main", "export const tick = x => x + 1;").unwrap();
let next = vm.call_export("mod:main", "tick", &[Value::Int(41)]).unwrap();
assert_eq!(next, Value::Int(42));
```

Create a separate runtime for each trust domain. Modules in one runtime share its capabilities. See [bundle loading and host limits](https://github.com/pipitry/pipit-engine/blob/main/docs/state.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
