//! Pure-Rust retained widget library, theme token contract, and spatial focus navigation
//! for Pipit UI v2.
//!
//! `pipit_ui::kit` depends strictly on `pipit-css` and `pipit_ui::dom` (zero Bevy, `wgpu`, or game deps)
//! and compiles on 100% stable Rust.

pub mod button;
pub mod focus;
pub mod modal;
pub mod scroll_list;
pub mod slider;
pub mod tabs;
pub mod theme;
pub mod virtual_list;

#[cfg(test)]
mod tests;

pub use button::{Button, ButtonProps, ButtonState, ButtonVariant};
pub use focus::{FocusDirection, SpatialNavConfig, spatial_navigate, spatial_navigate_with_config};
pub use modal::{Dialog, DialogProps, DialogState, Modal, ModalProps, ModalState};
pub use scroll_list::{ScrollAxis, ScrollList, ScrollListProps, ScrollListState, ScrollMetrics};
pub use slider::{Slider, SliderProps, SliderState};
pub use tabs::{TabItem, Tabs, TabsOrientation, TabsProps, TabsState};
pub use theme::{
    CONTRACT, DEFAULT_THEME, DEFAULT_THEME_SHEET, ThemeContractError, ThemePack, ThemeTokenKind,
    ThemeTokenSpec, assert_contract_tokens_present, validate_stylesheet, validate_theme_pack,
};
pub use virtual_list::{VirtualList, VirtualListMetrics, VirtualListState, VirtualRange};

/// Create a tagged element with one base class and optional DOM id.
pub(in crate::kit) fn create_kit_element(
    doc: &mut crate::dom::Document,
    parent: crate::dom::NodeId,
    tag: &str,
    class: &str,
    id: Option<&str>,
) -> crate::dom::NodeId {
    let node = doc.create_element(parent, tag);
    doc.set_class(node, class, true);
    if let Some(id) = id {
        doc.set_id(node, Some(id));
    }
    node
}
