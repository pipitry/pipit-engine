# pipit-ui-macros

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-ui-macros)

`pipit-ui-macros` checks templates and styles at compile time and generates code for the Pipit UI DOM.

- Derive `UiTemplate` from an external HTML and CSS pair.
- Validate an external `sheet!` or inline `css!` rule.
- Use `ui!` to retain a subtree or patch existing nodes.

## Cargo.toml

```toml
[dependencies]
pipit-ui-macros = "0.1"
pipit-ui = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — all four procedural macros. |

## Check a stylesheet during compilation

```rust
use pipit_ui::dom::Document;
use pipit_ui_macros::css;

let mut doc = Document::new();
let sheet = css! { button { opacity: 0.5; } };
doc.attach_static_sheet(sheet);
```

Generated code uses `::pipit_ui::dom` by default. Most applications can depend on `pipit-ui` alone and import its macro re-exports.

Resolve template paths relative to the caller’s manifest, not the Rust source file. See [templates and styles](https://github.com/pipitry/pipit-engine/blob/main/docs/ui.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
