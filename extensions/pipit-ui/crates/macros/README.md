# pipit-ui-macros

100% stable-Rust procedural macros for Pipit UI v2:

- `#[derive(UiTemplate)]` with external `.html` + `.css` files tracked via `include_str!`.
- `sheet!("...")` and `css! { ... }` with compile-time `pipit-css` validation and `<file>:<line>:<col>` errors.
- `ui!(retain ...)` and `ui!(patch ...)` escape-hatch DSL preserving `proc_macro2::Span` diagnostics.
