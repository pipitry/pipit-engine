//! Retained [`Button`] component with semantic variants, disabled state, and optional icon + label.

use crate::dom::{Document, NodeId};

/// Visual semantic variant for [`Button`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonVariant {
    #[default]
    Primary,
    Secondary,
    Ghost,
    Danger,
}

impl ButtonVariant {
    pub const fn class_name(self) -> &'static str {
        match self {
            Self::Primary => "kit-button--primary",
            Self::Secondary => "kit-button--secondary",
            Self::Ghost => "kit-button--ghost",
            Self::Danger => "kit-button--danger",
        }
    }
}

/// Declarative properties for [`Button`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ButtonProps<'a> {
    pub id: Option<&'a str>,
    pub label: &'a str,
    pub icon: Option<&'a str>,
    pub variant: ButtonVariant,
    pub disabled: bool,
    pub extra_class: Option<&'a str>,
}

/// Retained DOM handles for a mounted [`Button`].
#[derive(Clone, Debug)]
pub struct ButtonState {
    pub root: NodeId,
    pub icon_node: Option<NodeId>,
    pub label_node: NodeId,
    variant: ButtonVariant,
    extra_class: Option<String>,
}

/// Standard retained button supporting primary/secondary/ghost/danger variants, disabled state,
/// and optional icon + label.
pub struct Button;

impl Button {
    pub fn mount(doc: &mut Document, parent: NodeId, props: &ButtonProps<'_>) -> ButtonState {
        let root = doc.create_element(parent, "button");
        doc.set_class(root, "kit-button", true);
        doc.set_class(root, props.variant.class_name(), true);
        if let Some(id) = props.id {
            doc.set_id(root, Some(id));
        }
        if let Some(extra) = props.extra_class {
            for cls in extra.split_whitespace() {
                doc.set_class(root, cls, true);
            }
        }
        doc.set_disabled(root, props.disabled);

        let icon_node = props.icon.map(|src| {
            let img = doc.create_element(root, "img");
            doc.set_class(img, "kit-button-icon", true);
            doc.set_image_src(img, Some(src));
            img
        });

        let label_node = doc.create_element(root, "span");
        doc.set_class(label_node, "kit-button-label", true);
        doc.set_text(label_node, props.label);

        ButtonState {
            root,
            icon_node,
            label_node,
            variant: props.variant,
            extra_class: props.extra_class.map(str::to_owned),
        }
    }

    pub fn patch(doc: &mut Document, state: &mut ButtonState, props: &ButtonProps<'_>) {
        doc.set_id(state.root, props.id);
        if state.variant != props.variant {
            doc.set_class(state.root, state.variant.class_name(), false);
            doc.set_class(state.root, props.variant.class_name(), true);
            state.variant = props.variant;
        }
        if state.extra_class.as_deref() != props.extra_class {
            if let Some(prev) = &state.extra_class {
                for cls in prev.split_whitespace() {
                    doc.set_class(state.root, cls, false);
                }
            }
            if let Some(next) = props.extra_class {
                for cls in next.split_whitespace() {
                    doc.set_class(state.root, cls, true);
                }
            }
            state.extra_class = props.extra_class.map(str::to_owned);
        }
        doc.set_disabled(state.root, props.disabled);
        doc.set_text(state.label_node, props.label);

        match (state.icon_node, props.icon) {
            (Some(node), Some(src)) => doc.set_image_src(node, Some(src)),
            (Some(node), None) => {
                doc.remove_node(node);
                state.icon_node = None;
            }
            (None, Some(src)) => {
                let img = doc.create_element_before(state.root, Some(state.label_node), "img");
                doc.set_class(img, "kit-button-icon", true);
                doc.set_image_src(img, Some(src));
                state.icon_node = Some(img);
            }
            (None, None) => {}
        }
    }

    pub fn set_on_click<A: Send + Sync + Clone + 'static>(
        doc: &mut Document,
        state: &ButtonState,
        action: A,
    ) {
        doc.set_on_click(state.root, action);
    }

    pub fn node(state: &ButtonState) -> NodeId {
        state.root
    }
}
