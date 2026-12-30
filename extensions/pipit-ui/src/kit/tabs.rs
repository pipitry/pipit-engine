//! Retained [`Tabs`] component with controlled activation and Arrow / Home / End keyboard navigation.

use crate::dom::{Document, Key, NodeId};

/// Layout orientation determining which arrow keys navigate between tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TabsOrientation {
    #[default]
    Horizontal,
    Vertical,
}

/// Single tab entry inside [`TabsProps`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabItem<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub disabled: bool,
}

/// Declarative controlled properties for [`Tabs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabsProps<'a> {
    pub id: Option<&'a str>,
    pub items: &'a [TabItem<'a>],
    pub active: &'a str,
    pub orientation: TabsOrientation,
}

/// Retained DOM handles for a mounted [`Tabs`] bar.
#[derive(Clone, Debug)]
pub struct TabsState {
    pub root: NodeId,
    pub tabs: Vec<(String, NodeId, bool)>,
    pub active: String,
    pub orientation: TabsOrientation,
}

impl TabsState {
    pub fn tab_node(&self, id: &str) -> Option<NodeId> {
        self.tabs
            .iter()
            .find(|(tid, _, _)| tid == id)
            .map(|(_, node, _)| *node)
    }

    pub fn active_id(&self) -> &str {
        &self.active
    }
}

/// Action emitted into [`Document`] when a tab button is clicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabSelected(pub String);

/// Retained controlled tab bar with Arrow / Home / End keyboard navigation.
pub struct Tabs;

impl Tabs {
    pub fn mount(doc: &mut Document, parent: NodeId, props: &TabsProps<'_>) -> TabsState {
        let root = doc.create_element(parent, "nav");
        doc.set_class(root, "kit-tabs", true);
        if let Some(id) = props.id {
            doc.set_id(root, Some(id));
        }
        let mut state = TabsState {
            root,
            tabs: Vec::new(),
            active: props.active.to_owned(),
            orientation: props.orientation,
        };
        Self::sync_items(doc, &mut state, props);
        state
    }

    pub fn patch(doc: &mut Document, state: &mut TabsState, props: &TabsProps<'_>) {
        doc.set_id(state.root, props.id);
        state.active = props.active.to_owned();
        state.orientation = props.orientation;
        Self::sync_items(doc, state, props);
    }

    fn sync_items(doc: &mut Document, state: &mut TabsState, props: &TabsProps<'_>) {
        doc.set_class(
            state.root,
            "kit-tabs--vertical",
            props.orientation == TabsOrientation::Vertical,
        );
        let ids_match = state.tabs.len() == props.items.len()
            && state
                .tabs
                .iter()
                .zip(props.items.iter())
                .all(|((existing, _, _), item)| existing == item.id);
        if !ids_match {
            doc.clear_children(state.root);
            state.tabs.clear();
            for item in props.items {
                let btn = doc.create_element(state.root, "button");
                doc.set_class(btn, "kit-tab", true);
                doc.set_on_click(btn, TabSelected(item.id.to_owned()));
                state.tabs.push((item.id.to_owned(), btn, item.disabled));
            }
        }
        for ((_, node, disabled_slot), item) in state.tabs.iter_mut().zip(props.items.iter()) {
            *disabled_slot = item.disabled;
            let active = item.id == props.active && !item.disabled;
            doc.set_text(*node, item.label);
            doc.set_disabled(*node, item.disabled);
            doc.set_checked(*node, active);
            doc.set_class(*node, "is-active", active);
        }
    }

    /// Handle ArrowLeft/ArrowRight (or ArrowUp/ArrowDown for vertical) and Home/End navigation.
    /// Moves focus to the next enabled tab and returns `Some(tab_id)` for controlled selection.
    pub fn on_key_down(doc: &mut Document, state: &mut TabsState, key: Key) -> Option<String> {
        let enabled_indices: Vec<usize> = state
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, (_, _, disabled))| (!disabled).then_some(i))
            .collect();
        if enabled_indices.is_empty() {
            return None;
        }
        let current_idx = doc
            .focused_node()
            .and_then(|focused| state.tabs.iter().position(|(_, n, _)| *n == focused))
            .or_else(|| state.tabs.iter().position(|(id, _, _)| id == &state.active))
            .unwrap_or(enabled_indices[0]);

        let current_pos = enabled_indices
            .iter()
            .position(|&i| i == current_idx)
            .unwrap_or(0);

        let next_idx = match (state.orientation, key) {
            (TabsOrientation::Horizontal, Key::ArrowRight)
            | (TabsOrientation::Vertical, Key::ArrowDown) => {
                enabled_indices[(current_pos + 1) % enabled_indices.len()]
            }
            (TabsOrientation::Horizontal, Key::ArrowLeft)
            | (TabsOrientation::Vertical, Key::ArrowUp) => {
                enabled_indices[(current_pos + enabled_indices.len() - 1) % enabled_indices.len()]
            }
            (_, Key::Home) => enabled_indices[0],
            (_, Key::End) => *enabled_indices.last()?,
            _ => return None,
        };

        let (next_id, next_node, _) = &state.tabs[next_idx];
        doc.set_focus_node(Some(*next_node), true);
        Some(next_id.clone())
    }
}
