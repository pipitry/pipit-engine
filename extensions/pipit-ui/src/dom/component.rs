//! Retained component protocol and in-place keyed list reconciliation (`p-for` / `for ... key`).

use crate::dom::{Document, NodeId, Sheet};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// Retained UI component contract shared by `#[derive(UiTemplate)]` and hand-written components.
pub trait RetainedComponent {
    type Props<'a>;
    type State;
    type Action: Send + Sync + 'static;

    /// Primary stylesheet attached when this component mounts.
    const SHEET: &'static Sheet;

    /// Optional skin/theme stylesheets layered after `SHEET`.
    const SKINS: &'static [&'static Sheet] = &[];

    /// Mount the component's retained DOM subtree under `parent` and return its handle state.
    fn mount(doc: &mut Document, parent: NodeId, props: Self::Props<'_>) -> Self::State;

    /// Root/slot node of this component instance.
    fn slot(state: &Self::State) -> NodeId;

    /// Patch the retained DOM subtree in place with updated props.
    fn patch(doc: &mut Document, state: &mut Self::State, props: Self::Props<'_>);

    /// Optional post-patch render hook (default no-op).
    fn render(_doc: &mut Document, _state: &mut Self::State) {}

    /// Drain or translate the next component-scoped action from `doc`.
    fn action(doc: &mut Document, _state: &mut Self::State) -> Option<Self::Action> {
        doc.pop_action::<Self::Action>()
    }
}

/// Reusable keyed list container that patches items in place, preserves sibling static nodes,
/// safely deduplicates duplicate keys, and reuses existing `NodeId`s.
#[derive(Clone, Debug)]
pub struct KeyedList<K, S> {
    order: Vec<K>,
    entries: HashMap<K, (NodeId, S)>,
}

impl<K, S> Default for KeyedList<K, S> {
    fn default() -> Self {
        Self {
            order: Vec::new(),
            entries: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash + Clone, S> KeyedList<K, S> {
    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn get(&self, key: &K) -> Option<&(NodeId, S)> {
        self.entries.get(key)
    }

    /// Reconcile `items` under `parent`, preserving any unrelated static sibling nodes.
    pub fn reconcile<T>(
        &mut self,
        doc: &mut Document,
        parent: NodeId,
        items: impl IntoIterator<Item = (K, T)>,
        mount_item: impl FnMut(&mut Document, NodeId, &T) -> (NodeId, S),
        patch_item: impl FnMut(&mut Document, &mut S, &T),
    ) {
        self.reconcile_before(doc, parent, None, items, mount_item, patch_item);
    }

    /// Reconcile `items` under `parent` anchored immediately before `before_anchor` (if present):
    /// - Existing keys are patched in place (reusing their `NodeId`).
    /// - Duplicate keys in `items` patch the first entry in place without leaking or duplicating nodes.
    /// - New keys are mounted via `mount_item`.
    /// - Missing keys are removed from `doc` via deferred reaping.
    /// - Only this list's owned children are reordered; static siblings remain intact.
    pub fn reconcile_before<T>(
        &mut self,
        doc: &mut Document,
        parent: NodeId,
        before_anchor: Option<NodeId>,
        items: impl IntoIterator<Item = (K, T)>,
        mut mount_item: impl FnMut(&mut Document, NodeId, &T) -> (NodeId, S),
        mut patch_item: impl FnMut(&mut Document, &mut S, &T),
    ) {
        let mut next_order = Vec::new();
        let mut next_entries: HashMap<K, (NodeId, S)> = HashMap::new();

        for (key, item) in items {
            if let Some((_, existing_state)) = next_entries.get_mut(&key) {
                // Duplicate key in the same reconcile batch: update in place without leaking nodes.
                patch_item(doc, existing_state, &item);
                continue;
            }
            if let Some((node_id, mut item_state)) = self.entries.remove(&key) {
                patch_item(doc, &mut item_state, &item);
                next_order.push(key.clone());
                next_entries.insert(key, (node_id, item_state));
            } else {
                let (node_id, item_state) = mount_item(doc, parent, &item);
                next_order.push(key.clone());
                next_entries.insert(key, (node_id, item_state));
            }
        }

        // Destroy removed items.
        for (_, (removed_id, _)) in self.entries.drain() {
            doc.remove_node(removed_id);
        }

        let order_changed = self.order != next_order;
        self.order = next_order;
        self.entries = next_entries;

        if order_changed {
            let ordered_ids: Vec<NodeId> = self
                .order
                .iter()
                .filter_map(|k| self.entries.get(k).map(|(id, _)| *id))
                .collect();
            doc.reorder_subset(parent, &HashSet::new(), &ordered_ids, before_anchor)
                .expect("keyed items must mount unique direct children");
        }
    }

    pub fn clear(&mut self, doc: &mut Document) {
        for (_, (id, _)) in self.entries.drain() {
            doc.remove_node(id);
        }
        self.order.clear();
    }
}
