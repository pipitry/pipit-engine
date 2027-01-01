# pipit-pshd

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-pshd)

`pipit-pshd` reads a shader package for one logical entry point and one pipeline stage.

- Borrow shader code directly from the input bytes.
- Validate the directory, payload headers and binding layout.
- Select a device format against the host’s expected resource contract.

## Cargo.toml

```toml
[dependencies]
pipit-pshd = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — read and select shader payloads. |
| `encode` | Write packages offline with `encode`. |
| `portable` | Map bindings and normalize a private SPIR-V copy without compiler dependencies. |

## Describe a tint pass

```rust
use pipit_pshd::{Binding, Kind, Layout, Stage};

let layout = Layout::new(Stage::Fragment, [0; 3], vec![
    Binding { kind: Kind::Sampler, slot: 0, bytes: 0 },
    Binding { kind: Kind::Uniform, slot: 0, bytes: 16 },
]).unwrap();
assert_eq!(layout.count(Kind::Uniform), 1);
```

Pass this independent layout to `Shader::from_bytes(bytes)?.select("shade", &layout, supported)`. Do not use the package’s own layout as proof that it matches your bindings.

See [shader formats and binding rules](https://github.com/pipitry/pipit-engine/blob/main/docs/shaders.md). A checksum catches accidental damage; it does not authenticate code.

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
