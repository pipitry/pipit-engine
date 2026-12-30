# pipit_ui::kit

Pure-Rust retained UI component kit for Pipit UI v2 built on `pipit_ui::css` and `pipit_ui::dom`,
with zero Bevy, `wgpu`, or game-crate dependencies.

Provides:
- `ThemePack` & `CONTRACT` token validation
- Retained components: `Button`, `Modal` / `Dialog`, `Slider`, `Tabs`, `ScrollList`, `VirtualList`
- 2D spatial focus navigation (`spatial_navigate`) with modal focus-trap & `scroll_into_view`
