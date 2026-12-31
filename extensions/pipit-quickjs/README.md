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

## Repeated callbacks

`prepare_global` and `prepare_export` capture the current function in a
realm-local `PreparedCall`. Use `call_prepared` with VM values and `string_value`
for a string key. Use ordinary calls when the binding can change. Fulfilled
module namespaces stay live; pending modules still require job draining. Mount
missing static imports and retry loading.

**Discard and rebuild the `JsRealm` after any observed resource failure**
(`BudgetExceeded`, `Timeout`, `MemoryLimit` or `StackOverflow`). During module
evaluation or `drain_jobs`, detection stops further FIFO dispatch in that batch.
The host settles completed entries, marks tracked entries still `Waiting` as
`Failed` and blocks new `eval_module` and dynamic `import()` requests. This does
not cancel queued VM continuations or untracked dynamic import promises. With
`quickjs-oxide 0.6.0`, heap and stack rejections are classified by printed error
text. Internal OOM in an `execute_async` reaction without a promise capability
can go unreported, and callbacks nested across runtimes can retain interrupt state.

With `serde`, `json_to_js` builds plain data directly (numbers outside finite f64
use the captured parser). A host turn shares `interrupt_polls` and `timeout`
across conversion, execution and decoding, not necessarily a single Oxide API
entry. For that shared budget use `call_prepared_event_json` (key and JSON event, returning JSON),
`call_prepared_with_key_json` (key and JSON payload, typed result),
`call_prepared_value_json` (JSON arguments) or `call_prepared_json` (arbitrary
Serialize arguments, preserving JSON wire order and numeric spelling).
`js_to_json` and these calls use the original stringify intrinsic for unknown
objects. Only the event variant can directly read a returned, identity-checked
flat input object, without speculative getter or proxy reads. The 32-own-key
and 1024-UTF-16-unit per key/string checks decide eligibility after enumeration;
they do not cap Oxide's key-list allocation. See the [limits](https://github.com/pipitry/pipit-engine/blob/main/docs/state.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
