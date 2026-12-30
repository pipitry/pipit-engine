# pipit-css

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-css)

`pipit-css` parses and resolves the CSS subset used by Pipit UI without a window or renderer.

- Reject unsupported selectors, properties and values with source locations.
- Resolve the cascade and custom properties into computed styles.
- Inspect matching rules and trace individual properties.

## Cargo.toml

```toml
[dependencies]
pipit-css = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — parser, selector index, style resolution and tracing. |

## Validate a menu rule

```rust
use pipit_css::parse_stylesheet;

let sheet = parse_stylesheet("button { opacity: 0.5; }", "menu.css").unwrap();
assert_eq!(sheet.rules.len(), 1);
assert!(parse_stylesheet("button { opacity: ; }", "menu.css").is_err());
```

Pass a meaningful source name as the second argument so errors identify the right file. Use `parse_stylesheet_with_registry` for host-defined properties.

For compile-time checks, see [Pipit UI macros](https://docs.rs/pipit-ui-macros).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
