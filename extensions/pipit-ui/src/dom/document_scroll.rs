//! Scroll offset management, deferred post-layout clamping, scroll-into-view, and touch-drag scrolling.

use crate::dom::{Document, NodeId, document::TouchScrollState};
use pipit_css::Overflow;

const TOUCH_SCROLL_THRESHOLD_PX: f32 = 8.0;

impl Document {
    pub fn is_touch_scrolling(&self) -> bool {
        self.touch_scroll.is_some_and(|ts| ts.dragging)
    }

    pub fn has_active_touch(&self) -> bool {
        self.touch_scroll.is_some()
    }

    pub fn scroll_offset(&self, id: NodeId) -> [f32; 2] {
        self.node(id).map_or([0.0, 0.0], |n| n.scroll_offset)
    }

    pub(in crate::dom) fn commit_scroll_offset(
        &mut self,
        id: NodeId,
        target_x: f32,
        target_y: f32,
        allow_defer: bool,
    ) -> bool {
        let defer_clamp = allow_defer && self.dirty_flags().contains(crate::dom::Dirty::LAYOUT);
        let Some(node) = self.nodes.get_mut(id).filter(|n| !n.dead) else {
            return false;
        };
        let defer = defer_clamp || (allow_defer && !node.has_layout);
        let max_x = (node.layout.content_width - node.layout.width).max(0.0);
        let max_y = (node.layout.content_height - node.layout.height).max(0.0);
        let next_x = if target_x.is_finite() {
            if defer {
                target_x.max(0.0)
            } else {
                target_x.clamp(0.0, max_x)
            }
        } else {
            node.scroll_offset[0]
        };
        let next_y = if target_y.is_finite() {
            if defer {
                target_y.max(0.0)
            } else {
                target_y.clamp(0.0, max_y)
            }
        } else {
            node.scroll_offset[1]
        };
        if (next_x - node.scroll_offset[0]).abs() > 1e-3
            || (next_y - node.scroll_offset[1]).abs() > 1e-3
        {
            node.scroll_offset = [next_x, next_y];
            self.dirty
                .insert(crate::dom::Dirty::LAYOUT | crate::dom::Dirty::PAINT);
            true
        } else {
            false
        }
    }

    pub fn set_scroll_offset(&mut self, id: NodeId, offset: [f32; 2]) -> [f32; 2] {
        let _ = self.commit_scroll_offset(id, offset[0], offset[1], true);
        self.scroll_offset(id)
    }

    /// Reveal keyboard focus. If geometry may change, use the host's next
    /// `update` (including its viewport and text measurer), before hit testing.
    pub fn scroll_focus_into_view(&mut self) {
        let flags = self.dirty_flags();
        if flags.contains(crate::dom::Dirty::STYLE) || flags.contains(crate::dom::Dirty::LAYOUT) {
            self.pending_focus_scroll = self.focused_node();
        } else if let Some(id) = self.focused_node() {
            self.scroll_into_view(id);
        }
    }

    /// Adjust scrollable ancestors so `target`'s layout box lies inside each scroll container viewport.
    pub fn scroll_into_view(&mut self, target: NodeId) -> bool {
        let Some(target_box) = self.node(target).map(|n| n.layout) else {
            return false;
        };
        let mut cur = self.node(target).and_then(|n| n.parent);
        let mut scrolled = false;
        while let Some(pid) = cur {
            let Some(parent) = self.node(pid) else {
                break;
            };
            cur = parent.parent;
            let scroll_x = parent.computed.overflow.x == Overflow::Scroll;
            let scroll_y = parent.computed.overflow.y == Overflow::Scroll;
            if !scroll_x && !scroll_y {
                continue;
            }
            let pbox = parent.layout;
            let cur_off = parent.scroll_offset;
            let mut next = cur_off;
            if scroll_x {
                if target_box.x < pbox.x {
                    next[0] -= pbox.x - target_box.x;
                } else if target_box.right() > pbox.right() {
                    next[0] += target_box.right() - pbox.right();
                }
            }
            if scroll_y {
                if target_box.y < pbox.y {
                    next[1] -= pbox.y - target_box.y;
                } else if target_box.bottom() > pbox.bottom() {
                    next[1] += target_box.bottom() - pbox.bottom();
                }
            }
            let applied = self.set_scroll_offset(pid, next);
            if (applied[0] - cur_off[0]).abs() > 1e-3 || (applied[1] - cur_off[1]).abs() > 1e-3 {
                scrolled = true;
            }
        }
        scrolled
    }

    fn find_scrollable_ancestor(&self, start: Option<NodeId>) -> Option<NodeId> {
        let modal = self.modal_root();
        let mut cur = start;
        let mut fallback = None;
        while let Some(id) = cur {
            if let Some(m) = modal
                && !self.is_descendant_or_self(id, m)
            {
                break;
            }
            let Some(node) = self.node(id) else {
                break;
            };
            let scroll_x = node.computed.overflow.x == Overflow::Scroll;
            let scroll_y = node.computed.overflow.y == Overflow::Scroll;
            if scroll_x || scroll_y {
                let can_x = scroll_x && node.layout.content_width > node.layout.width + 0.5;
                let can_y = scroll_y && node.layout.content_height > node.layout.height + 0.5;
                if can_x || can_y {
                    return Some(id);
                }
                if fallback.is_none() {
                    fallback = Some(id);
                }
            }
            cur = node.parent;
        }
        fallback
    }

    fn apply_scroll_delta(&mut self, id: NodeId, delta_x: f32, delta_y: f32) -> bool {
        let Some((scroll_x, scroll_y, cur_off)) =
            self.nodes.get(id).filter(|n| !n.dead).map(|node| {
                (
                    node.computed.overflow.x == Overflow::Scroll,
                    node.computed.overflow.y == Overflow::Scroll,
                    node.scroll_offset,
                )
            })
        else {
            return false;
        };
        let target_x = if scroll_x {
            cur_off[0] + delta_x
        } else {
            cur_off[0]
        };
        let target_y = if scroll_y {
            cur_off[1] + delta_y
        } else {
            cur_off[1]
        };
        self.commit_scroll_offset(id, target_x, target_y, false)
    }

    pub(in crate::dom) fn on_touch_start(&mut self, x: f32, y: f32) -> bool {
        let hit = self.hit_tree.hit_test(x, y);
        let scroll_node = self.find_scrollable_ancestor(hit);
        let target = self.interactive_target(hit);
        let is_interactive = target.is_some_and(|id| self.is_interactive_node(id));
        if !is_interactive && scroll_node.is_none() {
            self.touch_scroll = None;
            return self.on_pointer_down(x, y);
        }
        self.touch_scroll = Some(TouchScrollState {
            start_x: x,
            start_y: y,
            last_x: x,
            last_y: y,
            scroll_node,
            dragging: false,
        });
        let pressed = self.on_pointer_down(x, y);
        pressed || scroll_node.is_some()
    }

    pub(in crate::dom) fn on_touch_move(&mut self, x: f32, y: f32) -> bool {
        let Some(mut ts) = self.touch_scroll else {
            return self.on_pointer_move(x, y);
        };
        if !ts.dragging {
            let dx = x - ts.start_x;
            let dy = y - ts.start_y;
            if let Some(scroll_id) = ts.scroll_node
                && dx * dx + dy * dy >= TOUCH_SCROLL_THRESHOLD_PX * TOUCH_SCROLL_THRESHOLD_PX
                && let Some((scroll_x, scroll_y)) =
                    self.nodes.get(scroll_id).filter(|n| !n.dead).map(|n| {
                        (
                            n.computed.overflow.x == Overflow::Scroll,
                            n.computed.overflow.y == Overflow::Scroll,
                        )
                    })
                && ((scroll_x && dx.abs() >= dy.abs()) || (scroll_y && dy.abs() >= dx.abs()))
            {
                ts.dragging = true;
                let init_dx = ts.start_x - x;
                let init_dy = ts.start_y - y;
                ts.last_x = x;
                ts.last_y = y;
                self.touch_scroll = Some(ts);
                // Cancel pressed/hovered state so lifting finger never fires a phantom click.
                self.on_pointer_leave();
                let _ = self.apply_scroll_delta(scroll_id, init_dx, init_dy);
                return true;
            }
            ts.last_x = x;
            ts.last_y = y;
            self.touch_scroll = Some(ts);
            return self.on_pointer_move(x, y);
        }
        let step_dx = ts.last_x - x;
        let step_dy = ts.last_y - y;
        ts.last_x = x;
        ts.last_y = y;
        self.touch_scroll = Some(ts);
        if let Some(scroll_id) = ts.scroll_node {
            let _ = self.apply_scroll_delta(scroll_id, step_dx, step_dy);
        }
        true
    }

    pub(in crate::dom) fn on_touch_end(&mut self, x: f32, y: f32) -> bool {
        let ts = self.touch_scroll.take();
        if ts.is_some_and(|t| t.dragging) {
            self.on_pointer_leave();
            return true;
        }
        let changed = self.on_pointer_up(x, y);
        self.on_pointer_leave() || changed
    }

    pub(in crate::dom) fn on_touch_cancel(&mut self) -> bool {
        let had = self.touch_scroll.take().is_some();
        self.on_pointer_leave() || had
    }

    pub(in crate::dom) fn on_wheel(&mut self, x: f32, y: f32, delta_x: f32, delta_y: f32) -> bool {
        let modal = self.modal_root();
        let mut cur = self.hit_tree.hit_test(x, y);
        while let Some(id) = cur {
            if let Some(m) = modal
                && !self.is_descendant_or_self(id, m)
            {
                return false;
            }
            let Some((scroll_x, scroll_y, cur_off, parent)) =
                self.nodes.get(id).filter(|n| !n.dead).map(|node| {
                    (
                        node.computed.overflow.x == Overflow::Scroll,
                        node.computed.overflow.y == Overflow::Scroll,
                        node.scroll_offset,
                        node.parent,
                    )
                })
            else {
                break;
            };
            if scroll_x || scroll_y {
                let target_x = if scroll_x {
                    cur_off[0] - delta_x
                } else {
                    cur_off[0]
                };
                let target_y = if scroll_y {
                    cur_off[1] - delta_y
                } else {
                    cur_off[1]
                };
                if self.commit_scroll_offset(id, target_x, target_y, false) {
                    return true;
                }
            }
            cur = parent;
        }
        false
    }
}
