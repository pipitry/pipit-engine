# pipit-ui

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-ui)

`pipit-ui` turns a retained tree of styled controls into clipped draw batches and glyph uploads.

- Mount templates or construct nodes with inline macros.
- Update layout, focus and input even when rendering is throttled.
- Use a host renderer or submit through a shared GPU contract.

## Cargo.toml

```toml
[dependencies]
pipit-ui = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — DOM, Kit, CSS, macros and text with a host rasterizer. |
| `hot-reload` | Reload styles during development. |
| `gpu` | `gpu::Submitter` with a `GpuFrame` callback or a typed `Canvas<G>`, without selecting a driver. |
| `sdl` | Adds the concrete SDL3 frame callback to `gpu`, independent of font rasterization. |
| `ttf` | SDL3_ttf font rasterizer; requires SDL3 and SDL3_ttf. |

## Change a label without replacing its node

```rust
use pipit_ui::{css, dom::{Document, NodeId}, ui};

let mut doc = Document::new();
let root = doc.root();
doc.attach_static_sheet(css!("button { background-color: #112233; }"));
let mut button = NodeId::default();
ui!(retain doc, root => { button(ref = &mut button) { "Play" } });
ui!(patch doc => { button { text = "Resume" } });
assert_eq!(doc.text(button), "Resume");
```

Keep the document alive between frames. Once a `UiRuntime` owns it, call `advance` for input and `prepare_frame` only when ready to consume uploads. See [UI integration](https://github.com/pipitry/pipit-engine/blob/main/docs/ui.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
