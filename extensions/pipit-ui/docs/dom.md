# pipit_ui::dom

Pure-Rust retained DOM kernel for Pipit UI v2.

- Zero Bevy, wgpu, or game-crate dependencies.
- Versioned `SlotMap<NodeId, Node>` tree with dangling-safe access and frame-budgeted deferred reaping.
- 4-stage dirty pipeline (`ANIM | STYLE | LAYOUT | PAINT`) with zero-work idle sleep (`needs_redraw: false`).
- Headless `dom_snapshot()` and DevTools `style_trace(node_id)` inspection.

## Live HUD probe

Run `cargo test --locked --release -p pipit-ui --test dom_hud -- --nocapture`.
The test counts allocations on the calling thread across real input, `set_text`
and `update`, with four warm-up frames per case. It checks layout runs, display
versions, actual commands and hit coordinates, including a geometry-changing
hover control. It does not measure renderer work.

Each node retains its current cascade and up to three alternate states keyed by
relevant pseudo flags and the parent's cascade revision. Cold or evicted states,
larger payloads and new high-water marks can allocate. Text edits recheck the
statically dispatched `TextMeasurer` at previously observed widths; changed metrics or incomplete
samples fall back to normal layout. A host replacing fonts asynchronously must
still call `mark_layout_dirty()`.
