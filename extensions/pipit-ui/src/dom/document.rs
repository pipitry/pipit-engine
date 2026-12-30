//! Retained DOM [`Document`]: node mutations, 4-stage dirty pipeline, hot-reload, and inspection.

use crate::dom::{
    ActionBus, CustomSlotId, Dirty, DisplayList, HitTestTree, LayoutBox, Node, NodeId, PseudoState,
    Viewport, anim::AnimationStore, event::NodeActivated, layout::LayoutEngine, sheet::LiveSheet,
};
use pipit_css::{ComputedStyle, CssError, PropertyRegistry, StyleResolver};
use slotmap::SlotMap;
use std::collections::{HashMap, HashSet, VecDeque};

pub(in crate::dom) type ClickCallback = Box<dyn Fn(&mut ActionBus) + Send + Sync>;

#[derive(Clone, Copy, Debug)]
pub(in crate::dom) struct TouchScrollState {
    pub(in crate::dom) start_x: f32,
    pub(in crate::dom) start_y: f32,
    pub(in crate::dom) last_x: f32,
    pub(in crate::dom) last_y: f32,
    pub(in crate::dom) scroll_node: Option<NodeId>,
    pub(in crate::dom) dragging: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReorderError {
    InvalidParent,
    InvalidAnchor,
    NotPermutation,
}

/// Root container owning the retained DOM tree, stylesheets, Taffy layout, and [`DisplayList`].
pub struct Document {
    // Zero until first mounted. Travels with the tree even across mem::swap.
    pub(crate) host_token: u64,
    pub(in crate::dom) nodes: SlotMap<NodeId, Node>,
    pub(in crate::dom) root: NodeId,
    pub(in crate::dom) sheets: Vec<LiveSheet>,
    pub(in crate::dom) resolver: StyleResolver,
    pub(in crate::dom) registry: PropertyRegistry,
    pub(in crate::dom) anim: AnimationStore,
    pub(in crate::dom) layout_engine: LayoutEngine,
    pub(in crate::dom) safe_layout: bool,
    pub(in crate::dom) display: DisplayList,
    pub(in crate::dom) hit_tree: HitTestTree,
    pub(in crate::dom) paint_scratch: crate::dom::display::PaintScratch,
    pub(in crate::dom) traversal: Vec<NodeId>,
    pub(in crate::dom) pending_text: smallvec::SmallVec<[NodeId; 4]>,
    pub(in crate::dom) dirty: Dirty,
    pub(in crate::dom) last_viewport: Option<Viewport>,
    pub(in crate::dom) last_now_ms: u64,
    pub(in crate::dom) reap_queue: VecDeque<NodeId>,
    pub(in crate::dom) hovered: Option<NodeId>,
    pub(in crate::dom) active: Option<NodeId>,
    pub(in crate::dom) focused: Option<NodeId>,
    pub(in crate::dom) pending_focus_scroll: Option<NodeId>,
    pub(in crate::dom) modal_root: Option<NodeId>,
    modal_epoch: u64,
    pub(in crate::dom) pre_modal_focus: Option<NodeId>,
    pub(in crate::dom) touch_scroll: Option<TouchScrollState>,
    pub(in crate::dom) actions: ActionBus,
    pub(in crate::dom) click_handlers: HashMap<NodeId, ClickCallback>,
    pub(in crate::dom) activated: Vec<NodeActivated>,
    pub(in crate::dom) press_seq: u64,
    pub(in crate::dom) layout_runs: u64,
    pub(in crate::dom) restyle_runs: u64,
    pub(in crate::dom) hot_reload_errors: Vec<CssError>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let mut nodes = SlotMap::with_key();
        let root = nodes.insert(Node::new_element("div"));
        Self {
            host_token: 0,
            nodes,
            root,
            sheets: Vec::new(),
            resolver: StyleResolver::default(),
            registry: PropertyRegistry::with_builtins(),
            anim: AnimationStore::default(),
            layout_engine: LayoutEngine::default(),
            safe_layout: false,
            display: DisplayList::default(),
            hit_tree: HitTestTree::default(),
            paint_scratch: Default::default(),
            traversal: Vec::new(),
            pending_text: Default::default(),
            dirty: Dirty::ALL,
            last_viewport: None,
            last_now_ms: 0,
            reap_queue: VecDeque::new(),
            hovered: None,
            active: None,
            focused: None,
            pending_focus_scroll: None,
            modal_root: None,
            modal_epoch: 0,
            pre_modal_focus: None,
            touch_scroll: None,
            actions: ActionBus::default(),
            click_handlers: HashMap::new(),
            activated: Vec::new(),
            press_seq: 0,
            layout_runs: 0,
            restyle_runs: 0,
            hot_reload_errors: Vec::new(),
        }
    }

    pub(crate) fn bind_host(&mut self, token: u64) {
        // Keep initial authored focus and queued actions, not the previous
        // window's keyboard target (including a deferred modal restore).
        if self.host_token != 0 {
            self.set_focus_node(None, false);
            self.pre_modal_focus = None;
            self.pending_focus_scroll = None;
        }
        self.host_token = token;
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some_and(|n| !n.dead)
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id).filter(|n| !n.dead)
    }

    pub fn display_list(&self) -> &DisplayList {
        &self.display
    }

    pub fn hit_tree(&self) -> &HitTestTree {
        &self.hit_tree
    }

    pub fn dirty_flags(&self) -> Dirty {
        // An edit may change intrinsic sizes. Keep reporting the pending layout
        // until update can prove otherwise using the host's text measurer.
        if self.pending_text.is_empty() {
            self.dirty
        } else {
            self.dirty | Dirty::LAYOUT
        }
    }

    pub fn pending_reap_count(&self) -> usize {
        self.reap_queue.len()
    }

    pub fn layout_run_count(&self) -> u64 {
        self.layout_runs
    }

    pub fn restyle_run_count(&self) -> u64 {
        self.restyle_runs
    }

    pub fn press_seq(&self) -> u64 {
        self.press_seq
    }

    pub fn modal_root(&self) -> Option<NodeId> {
        self.modal_root.filter(|&id| self.contains(id))
    }

    pub(crate) fn modal_epoch(&self) -> u64 {
        self.modal_epoch
    }

    pub(in crate::dom) fn change_modal_scope(&mut self, root: Option<NodeId>) {
        // Opening and closing between two host ticks is still a scope change.
        self.modal_epoch = self.modal_epoch.wrapping_add(1);
        self.modal_root = root;
        if self.has_active_touch() {
            self.on_touch_cancel();
        }
    }

    pub fn layout_box(&self, id: NodeId) -> LayoutBox {
        self.node(id).map_or(LayoutBox::default(), |n| n.layout)
    }

    pub fn computed_style(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.node(id).map(|n| &n.computed)
    }

    /// Fit layout (including viewport units) inside the safe rectangle, keeping
    /// the full surface for paint and hit coordinates. A decorative element or
    /// container marked `pipit-bleed` spans the original canvas; its children
    /// still use their solved safe positions. Off by default for env()-only users.
    pub fn set_safe_layout(&mut self, enabled: bool) {
        if self.safe_layout != enabled {
            self.safe_layout = enabled;
            self.mark_all_style_dirty();
        }
    }

    /// Force a Taffy layout & paint pass (e.g., when async fonts finish loading).
    pub fn mark_layout_dirty(&mut self) {
        for (_, node) in &mut self.nodes {
            if !node.dead {
                node.dirty.insert(Dirty::LAYOUT | Dirty::PAINT);
            }
        }
        self.dirty.insert(Dirty::LAYOUT | Dirty::PAINT);
    }

    pub(in crate::dom) fn mark_all_style_dirty(&mut self) {
        for (_, node) in &mut self.nodes {
            if !node.dead {
                node.cascade.invalidate();
                node.dirty
                    .insert(Dirty::STYLE | Dirty::LAYOUT | Dirty::PAINT);
            }
        }
        self.dirty
            .insert(Dirty::STYLE | Dirty::LAYOUT | Dirty::PAINT);
    }

    pub(in crate::dom) fn mark_style_only(&mut self) {
        for (_, node) in &mut self.nodes {
            if !node.dead {
                node.cascade.invalidate();
                node.dirty.insert(Dirty::STYLE);
            }
        }
        self.dirty.insert(Dirty::STYLE);
    }

    fn insert_child_node(
        &mut self,
        parent: NodeId,
        before: Option<NodeId>,
        mut node: Node,
    ) -> NodeId {
        if !self.contains(parent) {
            return NodeId::default();
        }
        node.parent = Some(parent);
        let id = self.nodes.insert(node);
        if let Some(p) = self.nodes.get_mut(parent) {
            if let Some(anchor) = before
                && let Some(pos) = p.children.iter().position(|&c| c == anchor)
            {
                p.children.insert(pos, id);
            } else {
                p.children.push(id);
            }
            p.dirty.insert(Dirty::LAYOUT | Dirty::PAINT);
        }
        self.dirty
            .insert(Dirty::STYLE | Dirty::LAYOUT | Dirty::PAINT);
        id
    }

    pub fn create_element(&mut self, parent: NodeId, tag: &str) -> NodeId {
        self.insert_child_node(parent, None, Node::new_element(tag))
    }

    pub fn create_element_before(
        &mut self,
        parent: NodeId,
        before: Option<NodeId>,
        tag: &str,
    ) -> NodeId {
        self.insert_child_node(parent, before, Node::new_element(tag))
    }

    pub fn create_text(&mut self, parent: NodeId, text: &str) -> NodeId {
        self.insert_child_node(parent, None, Node::new_text(text))
    }

    pub fn create_anchor(&mut self, parent: NodeId) -> NodeId {
        self.insert_child_node(parent, None, Node::new_anchor())
    }

    /// Logically remove a node and its entire subtree, queueing physical freeing across frames.
    pub fn remove_node(&mut self, id: NodeId) {
        if id == self.root || !self.contains(id) {
            return;
        }
        // Clear touch pseudo chains while the ancestors are still connected.
        if self
            .modal_root
            .is_some_and(|m| self.is_descendant_or_self(m, id))
        {
            self.change_modal_scope(None);
        }
        let parent_id = self.nodes.get(id).and_then(|n| n.parent);
        if let Some(pid) = parent_id
            && let Some(parent) = self.nodes.get_mut(pid)
        {
            parent.children.retain(|c| *c != id);
            parent.dirty.insert(Dirty::LAYOUT | Dirty::PAINT);
        }
        let mut cleared_hover = false;
        let mut cleared_active = false;
        let mut removed_set = HashSet::new();
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            if let Some(node) = self.nodes.get_mut(cur) {
                if node.dead {
                    continue;
                }
                node.dead = true;
                node.parent = None;
                let kids = std::mem::take(&mut node.children);
                stack.extend(kids);
                self.reap_queue.push_back(cur);
                removed_set.insert(cur);
            }
            if self.hovered == Some(cur) {
                self.hovered = None;
                cleared_hover = true;
            }
            if self.active == Some(cur) {
                self.active = None;
                cleared_active = true;
            }
            if self.focused == Some(cur) {
                self.focused = None;
            }
            if self.pre_modal_focus == Some(cur) {
                self.pre_modal_focus = None;
            }
            if self
                .touch_scroll
                .is_some_and(|ts| ts.scroll_node == Some(cur))
            {
                self.touch_scroll = None;
            }
            self.click_handlers.remove(&cur);
            self.anim.remove_node(cur);
            self.layout_engine.remove_node(cur);
        }
        if !removed_set.is_empty() {
            self.activated.retain(|ev| !removed_set.contains(&ev.node));
        }
        if let Some(pid) = parent_id {
            if cleared_hover {
                self.set_pseudo_chain(pid, PseudoState::HOVER, false);
            }
            if cleared_active {
                self.set_pseudo_chain(pid, PseudoState::ACTIVE, false);
            }
        }
        self.dirty.insert(Dirty::LAYOUT | Dirty::PAINT);
    }

    pub fn clear_children(&mut self, parent: NodeId) {
        let Some(children) = self.node(parent).map(|n| n.children.clone()) else {
            return;
        };
        for cid in children {
            self.remove_node(cid);
        }
    }

    pub fn set_id(&mut self, id: NodeId, value: Option<&str>) {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        let next = value.map(str::to_owned);
        if node.id_attr != next {
            node.id_attr = next;
            self.mark_subtree_style_dirty(id);
        }
    }

    pub fn set_host(&mut self, id: NodeId, is_host: bool) {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        if node.is_host != is_host {
            node.is_host = is_host;
            self.mark_subtree_style_dirty(id);
        }
    }

    pub fn set_class(&mut self, id: NodeId, class: &str, enabled: bool) {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        let has = node.classes.iter().any(|c| c == class);
        if has == enabled {
            return;
        }
        if enabled {
            node.classes.push(class.to_owned());
        } else {
            node.classes.retain(|c| c != class);
        }
        self.mark_subtree_style_dirty(id);
    }

    pub fn set_classes(&mut self, id: NodeId, classes: &str) {
        let next: Vec<String> = classes.split_whitespace().map(str::to_owned).collect();
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        if node.classes != next {
            node.classes = next;
            self.mark_subtree_style_dirty(id);
        }
    }

    pub fn set_part(&mut self, id: NodeId, part: Option<&str>) {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        let next = part.map(str::to_owned);
        if node.part != next {
            node.part = next;
            self.mark_subtree_style_dirty(id);
        }
    }

    /// Reuse the node's text buffer. On update, unchanged measurements at all
    /// cached widths allow a repaint without invalidating intrinsic layout.
    ///
    /// ```
    /// use pipit_ui::dom::{ApproximateTextMeasurer, Document, Viewport};
    /// let mut doc = Document::new();
    /// let score = doc.create_text(doc.root(), "100");
    /// let viewport = Viewport::default();
    /// doc.update(0, viewport, &mut ApproximateTextMeasurer);
    /// let layouts = doc.layout_run_count();
    /// doc.set_text(score, "101");
    /// assert!(doc.update(16, viewport, &mut ApproximateTextMeasurer).needs_redraw);
    /// assert_eq!(doc.layout_run_count(), layouts);
    /// ```
    pub fn set_text(&mut self, id: NodeId, text: &str) {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        if node.text != text {
            node.text.clear();
            node.text.push_str(text);
            if !node.dirty.contains(Dirty::LAYOUT) {
                self.pending_text.push(id);
            }
            node.dirty.insert(Dirty::LAYOUT | Dirty::PAINT);
            self.dirty.insert(Dirty::PAINT);
        }
    }

    pub fn text(&self, id: NodeId) -> &str {
        self.node(id).map_or("", |n| n.text.as_str())
    }

    pub fn set_image_src(&mut self, id: NodeId, src: Option<&str>) {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        let next = src.map(str::to_owned);
        if node.image_src != next {
            node.image_src = next;
            node.dirty.insert(Dirty::PAINT);
            self.dirty.insert(Dirty::PAINT);
        }
    }

    pub fn set_custom_slot(&mut self, id: NodeId, slot_id: Option<CustomSlotId>) {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return;
        };
        if node.custom_slot != slot_id {
            node.custom_slot = slot_id;
            node.dirty.insert(Dirty::PAINT);
            self.dirty.insert(Dirty::PAINT);
        }
    }

    pub fn set_disabled(&mut self, id: NodeId, disabled: bool) {
        self.set_pseudo(id, PseudoState::DISABLED, disabled);
    }

    pub fn set_checked(&mut self, id: NodeId, checked: bool) {
        self.set_pseudo(id, PseudoState::CHECKED, checked);
    }

    pub fn set_on_click<A: Send + Sync + Clone + 'static>(&mut self, id: NodeId, action: A) {
        if !self.contains(id) {
            return;
        }
        self.click_handlers.insert(
            id,
            Box::new(move |bus| {
                bus.emit(action.clone());
            }),
        );
    }

    pub fn set_click_tag(&mut self, id: NodeId, tag: impl Into<String>) {
        if let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) {
            node.click_tag = Some(tag.into());
        }
    }

    pub fn emit<A: Send + Sync + 'static>(&mut self, action: A) {
        self.actions.emit(action);
    }

    pub fn actions_pending(&self) -> bool {
        !self.actions.is_empty()
    }

    pub fn pop_action<A: Send + Sync + 'static>(&mut self) -> Option<A> {
        self.actions.pop::<A>()
    }

    pub fn drain_actions<A: Send + Sync + 'static>(&mut self) -> Vec<A> {
        self.actions.drain::<A>()
    }

    pub fn drain_activated(&mut self) -> Vec<NodeActivated> {
        std::mem::take(&mut self.activated)
    }

    /// Clear per-frame transient activation events (called by host at frame boundary).
    pub fn clear_frame_events(&mut self) {
        self.activated.clear();
    }

    pub(in crate::dom) fn mark_subtree_style_dirty(&mut self, root: NodeId) {
        self.traversal.push(root);
        while let Some(cur) = self.traversal.pop() {
            if let Some(node) = self.nodes.get_mut(cur)
                && !node.dead
            {
                node.cascade.invalidate();
                node.dirty.insert(Dirty::STYLE);
                self.traversal.extend_from_slice(&node.children);
            }
        }
        self.dirty.insert(Dirty::STYLE);
    }

    pub(in crate::dom) fn set_pseudo(
        &mut self,
        id: NodeId,
        flag: PseudoState,
        enabled: bool,
    ) -> bool {
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return false;
        };
        if node.pseudo.set(flag, enabled) {
            // Unstyled focus changes leave the current geometry usable for immediate navigation.
            if matches!(flag, PseudoState::FOCUS | PseudoState::FOCUS_VISIBLE)
                && !node.cascade.observes(flag)
            {
                return true;
            }
            // Descendants observe their parent's cascade revision during the
            // single top-down pass, not a subtree walk per pointer ancestor.
            node.dirty.insert(Dirty::STYLE);
            self.dirty.insert(Dirty::STYLE);
            true
        } else {
            false
        }
    }
}
