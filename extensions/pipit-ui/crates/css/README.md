# pipit-css

Pure-Rust, fail-fast Game CSS subset engine for Pipit UI v2.

- Zero Bevy, wgpu, or game-crate dependencies.
- Strict property and selector whitelist with exact `<file>:<line>:<col>` diagnostics.
- Supports CSS custom properties (`--*`, `var()`), `calc()`/`min()`/`max()`/`clamp()`/`env()`, `oklch()`, `linear-gradient()`, `@keyframes`, `transition`, and DevTools-style `StyleTrace`.
