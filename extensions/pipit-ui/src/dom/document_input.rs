//! Input, hover/active/focus state transitions, modal trapping, scroll, and keyboard navigation.

use crate::dom::{
    Document, Key, NodeId, PointerButton, PseudoState, UiInputEvent, event::NodeActivated,
};
use pipit_css::{Display, Visibility};

impl Document {
    /// Dispatch a pointer, wheel, or keyboard event into the retained DOM.
    /// Returns `true` if the event mutated UI state or triggered an action.
    pub fn dispatch_input(&mut self, event: UiInputEvent) -> bool {
        match event {
            UiInputEvent::PointerMove { x, y } => self.on_pointer_move(x, y),
            UiInputEvent::PointerDown { x, y, button } => {
                if button == PointerButton::Primary {
                    self.on_pointer_down(x, y)
                } else {
                    false
                }
            }
            UiInputEvent::PointerUp { x, y, button } => {
                if button == PointerButton::Primary {
                    self.on_pointer_up(x, y)
                } else {
                    false
                }
            }
            UiInputEvent::PointerLeave => self.on_pointer_leave(),
            UiInputEvent::TouchStart { x, y } => self.on_touch_start(x, y),
            UiInputEvent::TouchMove { x, y } => self.on_touch_move(x, y),
            UiInputEvent::TouchEnd { x, y } => self.on_touch_end(x, y),
            UiInputEvent::TouchCancel => self.on_touch_cancel(),
            UiInputEvent::Wheel {
                x,
                y,
                delta_x,
                delta_y,
            } => self.on_wheel(x, y, delta_x, delta_y),
            UiInputEvent::KeyDown { key, shift } => self.on_key_down(key, shift),
            UiInputEvent::KeyUp { .. } => false,
        }
    }

    pub fn hovered_node(&self) -> Option<NodeId> {
        self.hovered.filter(|&id| self.contains(id))
    }

    pub fn active_node(&self) -> Option<NodeId> {
        self.active.filter(|&id| self.contains(id))
    }

    pub fn focused_node(&self) -> Option<NodeId> {
        self.focused.filter(|&id| self.contains(id))
    }

    pub fn set_focusable(&mut self, id: NodeId, focusable: bool) {
        if let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) {
            node.focusable = focusable;
        }
    }

    pub fn set_focus_node(&mut self, target: Option<NodeId>, focus_visible: bool) {
        self.set_focus(target, focus_visible);
    }

    pub fn focusable_nodes_in_scope(&self) -> Vec<NodeId> {
        let scope_root = self.modal_root().unwrap_or(self.root);
        let mut out = Vec::new();
        self.collect_focusables(scope_root, &mut out);
        out
    }

    pub(in crate::dom) fn first_focusable(&mut self) -> Option<NodeId> {
        self.with_focusables(|nodes| nodes.first().copied())
    }

    fn with_focusables<T>(&mut self, select: impl FnOnce(&[NodeId]) -> T) -> T {
        let mut nodes = std::mem::take(&mut self.traversal);
        self.collect_focusables(self.modal_root().unwrap_or(self.root), &mut nodes);
        let result = select(&nodes);
        nodes.clear();
        self.traversal = nodes;
        result
    }

    /// Clear hover, active, focus, touch scroll, and queued actions (e.g., when a v1 modal or section takes over).
    pub fn clear_interaction_state(&mut self) {
        self.touch_scroll = None;
        self.on_pointer_leave();
        self.set_focus(None, false);
        self.actions.clear();
        self.activated.clear();
    }

    /// Restrict focus traversal, pointer targeting, `activate_node`, and `Escape` to `modal`'s subtree.
    /// Keep valid focus inside the new modal; passing `None` restores the previous focus.
    pub fn set_modal_root(&mut self, modal: Option<NodeId>) {
        let next_modal = modal.filter(|&id| self.contains(id));
        if self.modal_root == next_modal {
            return;
        }
        if let Some(m) = next_modal {
            if self.modal_root.is_none() {
                self.pre_modal_focus = self.focused_node();
            }
            if let Some(h) = self.hovered
                && !self.is_descendant_or_self(h, m)
            {
                self.hovered = None;
                self.set_pseudo_chain(h, PseudoState::HOVER, false);
            }
            if let Some(a) = self.active
                && !self.is_descendant_or_self(a, m)
            {
                self.active = None;
                self.set_pseudo_chain(a, PseudoState::ACTIVE, false);
            }
            self.change_modal_scope(Some(m));
            // Calling set_focus even with the same node resets :focus-visible.
            if !self.focused.is_some_and(|id| {
                self.node(id).is_some_and(|n| n.focusable) && self.is_node_interactable(id)
            }) {
                let first = self.first_focusable();
                self.set_focus(first, false);
            }
        } else {
            self.change_modal_scope(None);
            let restore = self
                .pre_modal_focus
                .take()
                .filter(|&id| self.is_node_interactable(id));
            self.set_focus(restore, false);
        }
    }

    pub fn is_interactive_node(&self, id: NodeId) -> bool {
        let Some(node) = self.node(id) else {
            return false;
        };
        node.tag() == "button"
            || node.focusable
            || node.click_tag.is_some()
            || self.click_handlers.contains_key(&id)
    }

    pub fn is_descendant_or_self(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut cur = Some(id);
        while let Some(nid) = cur {
            if nid == ancestor {
                return true;
            }
            cur = self.node(nid).and_then(|n| n.parent);
        }
        false
    }

    pub(in crate::dom) fn is_node_interactable(&self, id: NodeId) -> bool {
        if let Some(modal) = self.modal_root()
            && !self.is_descendant_or_self(id, modal)
        {
            return false;
        }
        let mut cur = Some(id);
        while let Some(nid) = cur {
            let Some(node) = self.node(nid) else {
                return false;
            };
            if node.is_anchor()
                || node.computed.display == Display::None
                || node.computed.visibility == Visibility::Hidden
                || node.pseudo.contains(PseudoState::DISABLED)
            {
                return false;
            }
            cur = node.parent;
        }
        true
    }

    pub(in crate::dom) fn interactive_target(&self, hit: Option<NodeId>) -> Option<NodeId> {
        let modal = self.modal_root();
        let mut cur = hit;
        while let Some(id) = cur {
            if let Some(m) = modal
                && !self.is_descendant_or_self(id, m)
            {
                return None;
            }
            let Some(node) = self.node(id) else {
                break;
            };
            if self.is_interactive_node(id) {
                return self.is_node_interactable(id).then_some(id);
            }
            cur = node.parent;
        }
        hit.filter(|&id| self.is_node_interactable(id))
    }

    pub(in crate::dom) fn on_pointer_move(&mut self, x: f32, y: f32) -> bool {
        let hit = self.interactive_target(self.hit_tree.hit_test(x, y));
        if hit == self.hovered {
            return false;
        }
        if let Some(prev) = self.hovered.take() {
            self.set_pseudo_chain(prev, PseudoState::HOVER, false);
        }
        if let Some(next) = hit {
            self.set_pseudo_chain(next, PseudoState::HOVER, true);
            self.hovered = Some(next);
        }
        true
    }

    pub(in crate::dom) fn on_pointer_leave(&mut self) -> bool {
        let mut changed = false;
        if let Some(prev) = self.hovered.take() {
            self.set_pseudo_chain(prev, PseudoState::HOVER, false);
            changed = true;
        }
        if let Some(prev) = self.active.take() {
            self.set_pseudo_chain(prev, PseudoState::ACTIVE, false);
            changed = true;
        }
        changed
    }

    pub(in crate::dom) fn on_pointer_down(&mut self, x: f32, y: f32) -> bool {
        let hit = self.interactive_target(self.hit_tree.hit_test(x, y));
        self.on_pointer_move(x, y);
        if let Some(prev) = self.active.take() {
            self.set_pseudo_chain(prev, PseudoState::ACTIVE, false);
        }
        if let Some(target) = hit {
            if !self.is_node_interactable(target) {
                return false;
            }
            self.set_pseudo_chain(target, PseudoState::ACTIVE, true);
            self.active = Some(target);
            self.set_focus(Some(target), false);
            if self.is_interactive_node(target) {
                self.press_seq = self.press_seq.wrapping_add(1);
            }
            return true;
        }
        if self.modal_root().is_none() {
            self.set_focus(None, false);
        }
        false
    }

    pub(in crate::dom) fn on_pointer_up(&mut self, x: f32, y: f32) -> bool {
        let released_over = self.interactive_target(self.hit_tree.hit_test(x, y));
        let Some(pressed) = self.active.take() else {
            return false;
        };
        self.set_pseudo_chain(pressed, PseudoState::ACTIVE, false);
        if released_over == Some(pressed) {
            self.activate_node(pressed);
        }
        true
    }

    fn on_key_down(&mut self, key: Key, shift: bool) -> bool {
        match key {
            Key::Tab | Key::ArrowDown | Key::ArrowRight => {
                self.move_focus(if key == Key::Tab && shift { -1 } else { 1 })
            }
            Key::ArrowUp | Key::ArrowLeft => self.move_focus(-1),
            Key::Enter | Key::Space => {
                if let Some(target) = self.focused_node()
                    && self.is_node_interactable(target)
                {
                    self.press_seq = self.press_seq.wrapping_add(1);
                    self.activate_node(target);
                    true
                } else {
                    false
                }
            }
            Key::Escape => {
                if self.modal_root().is_some() {
                    // Keep Escape confined to the modal subtree; do not blur back into underlying page.
                    if let Some(first) = self.first_focusable() {
                        self.set_focus(Some(first), true);
                    }
                    true
                } else if self.focused.is_some() {
                    self.set_focus(None, false);
                    true
                } else {
                    false
                }
            }
            Key::Home | Key::End | Key::PageUp | Key::PageDown => false,
        }
    }

    fn move_focus(&mut self, delta: isize) -> bool {
        let focused = self.focused_node();
        let next = self.with_focusables(|nodes| {
            let idx = nodes.iter().position(|&id| Some(id) == focused);
            match idx {
                Some(i) => {
                    Some(nodes[(i as isize + delta).rem_euclid(nodes.len() as isize) as usize])
                }
                None if delta < 0 => nodes.last().copied(),
                None => nodes.first().copied(),
            }
        });
        if next.is_none() {
            return false;
        }
        self.set_focus(next, true);
        true
    }

    fn collect_focusables(&self, id: NodeId, out: &mut Vec<NodeId>) {
        let Some(node) = self.node(id) else {
            return;
        };
        if node.is_anchor()
            || node.computed.display == Display::None
            || node.computed.visibility == Visibility::Hidden
            || node.pseudo.contains(PseudoState::DISABLED)
        {
            return;
        }
        if node.focusable {
            out.push(id);
        }
        for &cid in &node.children {
            self.collect_focusables(cid, out);
        }
    }

    fn set_focus(&mut self, target: Option<NodeId>, focus_visible: bool) {
        let target = target.filter(|&id| self.is_node_interactable(id));
        if self.focused == target {
            if let Some(id) = target {
                self.set_pseudo(id, PseudoState::FOCUS_VISIBLE, focus_visible);
            }
            return;
        }
        if let Some(prev) = self.focused.take() {
            self.set_pseudo(prev, PseudoState::FOCUS, false);
            self.set_pseudo(prev, PseudoState::FOCUS_VISIBLE, false);
        }
        if let Some(next) = target
            && self.node(next).is_some_and(|n| n.focusable)
        {
            self.set_pseudo(next, PseudoState::FOCUS, true);
            self.set_pseudo(next, PseudoState::FOCUS_VISIBLE, focus_visible);
            self.focused = Some(next);
        }
    }

    pub(in crate::dom) fn set_pseudo_chain(
        &mut self,
        start: NodeId,
        flag: PseudoState,
        enabled: bool,
    ) {
        let mut cur = Some(start);
        while let Some(id) = cur {
            self.set_pseudo(id, flag, enabled);
            cur = self.node(id).and_then(|n| n.parent);
        }
    }

    /// Programmatically activate a live, visible, non-disabled node within the active modal scope.
    pub fn activate_node(&mut self, id: NodeId) {
        if !self.is_node_interactable(id) {
            return;
        }
        let modal = self.modal_root();
        let mut cur = Some(id);
        while let Some(node_id) = cur {
            if let Some(m) = modal
                && !self.is_descendant_or_self(node_id, m)
            {
                return;
            }
            let click_tag = self.node(node_id).and_then(|n| n.click_tag.clone());
            if let Some(handler) = self.click_handlers.get(&node_id) {
                handler(&mut self.actions);
                self.activated.push(NodeActivated {
                    node: node_id,
                    click_tag,
                });
                return;
            }
            if click_tag.is_some() {
                self.activated.push(NodeActivated {
                    node: node_id,
                    click_tag,
                });
                return;
            }
            cur = self.node(node_id).and_then(|n| n.parent);
        }
    }
}
