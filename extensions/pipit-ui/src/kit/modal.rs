//! Retained [`Modal`] / [`Dialog`] component with backdrop scrim, focus trapping, and Escape closing.

use crate::dom::{Document, Key, NodeId};

/// Declarative properties for [`Modal`] / [`Dialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalProps<'a> {
    pub id: Option<&'a str>,
    pub title: &'a str,
    pub open: bool,
    pub close_on_escape: bool,
    pub close_on_backdrop: bool,
}

impl Default for ModalProps<'_> {
    fn default() -> Self {
        Self {
            id: None,
            title: "",
            open: false,
            close_on_escape: true,
            close_on_backdrop: true,
        }
    }
}

/// Retained DOM handles for a mounted [`Modal`] / [`Dialog`].
#[derive(Clone, Debug)]
pub struct ModalState {
    pub backdrop: NodeId,
    pub dialog: NodeId,
    pub title_node: NodeId,
    pub body_slot: NodeId,
    pub open: bool,
    pub close_on_escape: bool,
    pub close_on_backdrop: bool,
}

/// Standard modal dialog with scrim backdrop, automatic focus trap, and Escape dismissal.
pub struct Modal;

/// Alias for [`Modal`].
pub type Dialog = Modal;
/// Alias for [`ModalProps`].
pub type DialogProps<'a> = ModalProps<'a>;
/// Alias for [`ModalState`].
pub type DialogState = ModalState;

impl Modal {
    pub fn mount(doc: &mut Document, parent: NodeId, props: &ModalProps<'_>) -> ModalState {
        let backdrop =
            crate::kit::create_kit_element(doc, parent, "div", "kit-modal-backdrop", props.id);
        doc.set_class(backdrop, "is-closed", !props.open);

        let dialog =
            crate::kit::create_kit_element(doc, backdrop, "section", "kit-modal-dialog", None);
        let title_node = crate::kit::create_kit_element(doc, dialog, "h2", "kit-modal-title", None);
        doc.set_text(title_node, props.title);
        let body_slot = crate::kit::create_kit_element(doc, dialog, "div", "kit-modal-body", None);

        if props.open {
            doc.set_modal_root(Some(backdrop));
        }

        ModalState {
            backdrop,
            dialog,
            title_node,
            body_slot,
            open: props.open,
            close_on_escape: props.close_on_escape,
            close_on_backdrop: props.close_on_backdrop,
        }
    }

    pub fn patch(doc: &mut Document, state: &mut ModalState, props: &ModalProps<'_>) {
        doc.set_id(state.backdrop, props.id);
        doc.set_text(state.title_node, props.title);
        state.close_on_escape = props.close_on_escape;
        state.close_on_backdrop = props.close_on_backdrop;
        if state.open != props.open {
            state.open = props.open;
            doc.set_class(state.backdrop, "is-closed", !props.open);
            if props.open {
                doc.set_modal_root(Some(state.backdrop));
            } else if doc.modal_root() == Some(state.backdrop) {
                doc.set_modal_root(None);
            }
        }
    }

    /// Handle a key press while the modal is open. Returns `true` if the modal requests closing.
    pub fn handle_key(doc: &mut Document, state: &mut ModalState, key: Key) -> bool {
        if !state.open || !state.close_on_escape || key != Key::Escape {
            return false;
        }
        Self::close(doc, state);
        true
    }

    /// Handle a pointer click at logical coordinates `(x, y)`.
    /// Returns `true` if clicking the outer backdrop dismissed the modal.
    pub fn handle_backdrop_click(
        doc: &mut Document,
        state: &mut ModalState,
        x: f32,
        y: f32,
    ) -> bool {
        if !state.open || !state.close_on_backdrop {
            return false;
        }
        if doc.hit_tree().hit_test(x, y) == Some(state.backdrop) {
            Self::close(doc, state);
            return true;
        }
        false
    }

    /// Close the modal and release its focus trap on `doc`.
    pub fn close(doc: &mut Document, state: &mut ModalState) {
        if !state.open {
            return;
        }
        state.open = false;
        doc.set_class(state.backdrop, "is-closed", true);
        if doc.modal_root() == Some(state.backdrop) {
            doc.set_modal_root(None);
        }
    }

    /// Return the container node where callers mount dialog content.
    pub fn body(state: &ModalState) -> NodeId {
        state.body_slot
    }
}
