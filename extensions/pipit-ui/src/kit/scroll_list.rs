//! Retained [`ScrollList`] with wheel scrolling, touch/pointer drag, clamping, and scrollbar metrics.

use crate::dom::{Document, NodeId};

/// Scroll direction axis for [`ScrollList`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollAxis {
    #[default]
    Vertical,
    Horizontal,
}

/// Declarative properties for [`ScrollList`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollListProps<'a> {
    pub id: Option<&'a str>,
    pub axis: ScrollAxis,
    pub show_scrollbar: bool,
}

/// Exact viewport, content, and scrollbar thumb geometry computed from the current DOM layout.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollMetrics {
    pub scroll_offset: f32,
    pub viewport_extent: f32,
    pub content_extent: f32,
    pub max_scroll: f32,
    pub thumb_offset: f32,
    pub thumb_extent: f32,
    pub scrollable: bool,
}

/// Retained DOM handles and drag gesture state for [`ScrollList`].
#[derive(Clone, Debug)]
pub struct ScrollListState {
    pub root: NodeId,
    pub viewport: NodeId,
    pub content: NodeId,
    pub scrollbar_track: NodeId,
    pub scrollbar_thumb: NodeId,
    pub axis: ScrollAxis,
    pub dragging: bool,
    drag_origin_pos: f32,
    drag_origin_offset: f32,
    drag_moved: bool,
}

impl ScrollListState {
    pub fn content_slot(&self) -> NodeId {
        self.content
    }

    pub fn drag_moved(&self) -> bool {
        self.drag_moved
    }
}

const DRAG_SLOP_PX: f32 = 8.0;
const MIN_THUMB_PX: f32 = 24.0;

/// Scrollable list container supporting wheel + pointer/touch drag + scrollbar geometry.
pub struct ScrollList;

impl ScrollList {
    pub fn mount(
        doc: &mut Document,
        parent: NodeId,
        props: &ScrollListProps<'_>,
    ) -> ScrollListState {
        let root = doc.create_element(parent, "div");
        doc.set_class(root, "kit-scroll-root", true);
        if let Some(id) = props.id {
            doc.set_id(root, Some(id));
        }

        let viewport = doc.create_element(root, "div");
        doc.set_class(viewport, "kit-scroll-viewport", true);
        if props.axis == ScrollAxis::Horizontal {
            doc.set_inline_style(viewport, "overflow-x", "scroll");
            doc.set_inline_style(viewport, "overflow-y", "hidden");
        } else {
            doc.set_inline_style(viewport, "overflow-x", "hidden");
            doc.set_inline_style(viewport, "overflow-y", "scroll");
        }

        let content = doc.create_element(viewport, "div");
        doc.set_class(content, "kit-scroll-content", true);

        let scrollbar_track = doc.create_element(root, "div");
        doc.set_class(scrollbar_track, "kit-scrollbar-track", true);
        if !props.show_scrollbar {
            doc.set_inline_style(scrollbar_track, "display", "none");
        }

        let scrollbar_thumb = doc.create_element(scrollbar_track, "div");
        doc.set_class(scrollbar_thumb, "kit-scrollbar-thumb", true);

        ScrollListState {
            root,
            viewport,
            content,
            scrollbar_track,
            scrollbar_thumb,
            axis: props.axis,
            dragging: false,
            drag_origin_pos: 0.0,
            drag_origin_offset: 0.0,
            drag_moved: false,
        }
    }

    /// Compute clamped [`ScrollMetrics`] (including scrollbar thumb offset & extent) from DOM layout.
    pub fn metrics(doc: &Document, state: &ScrollListState) -> ScrollMetrics {
        let vp = doc.layout_box(state.viewport);
        let ct = doc.layout_box(state.content);
        let (viewport_extent, content_extent, dom_offset) = match state.axis {
            ScrollAxis::Vertical => (
                vp.height.max(0.0),
                vp.content_height.max(ct.height).max(0.0),
                doc.scroll_offset(state.viewport)[1],
            ),
            ScrollAxis::Horizontal => (
                vp.width.max(0.0),
                vp.content_width.max(ct.width).max(0.0),
                doc.scroll_offset(state.viewport)[0],
            ),
        };
        let max_scroll = (content_extent - viewport_extent).max(0.0);
        let scroll_offset = if dom_offset.is_finite() {
            dom_offset.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let scrollable = max_scroll > 0.5 && viewport_extent > 0.0;
        let track_box = doc.layout_box(state.scrollbar_track);
        let track_extent = match state.axis {
            ScrollAxis::Vertical => {
                if track_box.height > 0.0 {
                    track_box.height
                } else {
                    viewport_extent
                }
            }
            ScrollAxis::Horizontal => {
                if track_box.width > 0.0 {
                    track_box.width
                } else {
                    viewport_extent
                }
            }
        };
        let (thumb_extent, thumb_offset) = if scrollable && track_extent > 0.0 {
            let ratio = (viewport_extent / content_extent).clamp(0.0, 1.0);
            let extent = (track_extent * ratio).clamp(MIN_THUMB_PX.min(track_extent), track_extent);
            let travel = (track_extent - extent).max(0.0);
            let offset = (scroll_offset / max_scroll).clamp(0.0, 1.0) * travel;
            (extent, offset)
        } else {
            (track_extent, 0.0)
        };
        ScrollMetrics {
            scroll_offset,
            viewport_extent,
            content_extent,
            max_scroll,
            thumb_offset,
            thumb_extent,
            scrollable,
        }
    }

    /// Clamp and apply an explicit scroll offset, syncing the DOM scroll offset and scrollbar thumb.
    pub fn set_offset(doc: &mut Document, state: &mut ScrollListState, offset: f32) -> f32 {
        let m = Self::metrics(doc, state);
        let clamped = if offset.is_finite() {
            offset.clamp(0.0, m.max_scroll)
        } else {
            m.scroll_offset
        };
        let vec = match state.axis {
            ScrollAxis::Vertical => [0.0, clamped],
            ScrollAxis::Horizontal => [clamped, 0.0],
        };
        let applied = doc.set_scroll_offset(state.viewport, vec);
        Self::sync_scrollbar(doc, state);
        match state.axis {
            ScrollAxis::Vertical => applied[1],
            ScrollAxis::Horizontal => applied[0],
        }
    }

    /// Scroll by a wheel delta (`delta_px > 0` scrolls down/right along content).
    pub fn on_wheel(doc: &mut Document, state: &mut ScrollListState, delta_px: f32) -> bool {
        if !delta_px.is_finite() {
            return false;
        }
        let prev = Self::metrics(doc, state).scroll_offset;
        let next = Self::set_offset(doc, state, prev + delta_px);
        (next - prev).abs() > 1e-3
    }

    /// Begin pointer/touch drag scroll if `(x, y)` lies inside the scroll viewport.
    pub fn on_pointer_down(doc: &Document, state: &mut ScrollListState, x: f32, y: f32) -> bool {
        if !(x.is_finite() && y.is_finite()) {
            return false;
        }
        if !doc.hit_subtree(state.viewport, x, y) {
            return false;
        }
        state.dragging = true;
        state.drag_moved = false;
        state.drag_origin_pos = match state.axis {
            ScrollAxis::Vertical => y,
            ScrollAxis::Horizontal => x,
        };
        state.drag_origin_offset = Self::metrics(doc, state).scroll_offset;
        true
    }

    /// Drag-scroll with touch/pointer movement. Dragging up/left advances scroll offset.
    pub fn on_pointer_move(
        doc: &mut Document,
        state: &mut ScrollListState,
        x: f32,
        y: f32,
    ) -> bool {
        if !state.dragging || !(x.is_finite() && y.is_finite()) {
            return false;
        }
        let cur_pos = match state.axis {
            ScrollAxis::Vertical => y,
            ScrollAxis::Horizontal => x,
        };
        let delta = state.drag_origin_pos - cur_pos;
        if delta.abs() >= DRAG_SLOP_PX {
            state.drag_moved = true;
        }
        if !state.drag_moved {
            return false;
        }
        let prev = Self::metrics(doc, state).scroll_offset;
        let next = Self::set_offset(doc, state, state.drag_origin_offset + delta);
        (next - prev).abs() > 1e-3
    }

    /// Finish pointer/touch drag gesture.
    pub fn on_pointer_up(state: &mut ScrollListState) {
        state.dragging = false;
    }

    /// Cancel pointer/touch drag gesture on focus loss or touch cancel.
    pub fn cancel_drag(state: &mut ScrollListState) {
        state.dragging = false;
        state.drag_moved = false;
    }

    /// Scroll the list so `target` becomes visible inside its viewport.
    pub fn scroll_into_view(
        doc: &mut Document,
        state: &mut ScrollListState,
        target: NodeId,
    ) -> bool {
        let changed = doc.scroll_into_view(target);
        Self::sync_scrollbar(doc, state);
        changed
    }

    /// Update scrollbar thumb inline styles from current layout metrics.
    pub fn sync_scrollbar(doc: &mut Document, state: &ScrollListState) -> ScrollMetrics {
        let m = Self::metrics(doc, state);
        doc.set_class(state.scrollbar_track, "is-hidden", !m.scrollable);
        match state.axis {
            ScrollAxis::Vertical => {
                doc.set_inline_style(
                    state.scrollbar_thumb,
                    "top",
                    &format!("{:.2}px", m.thumb_offset),
                );
                doc.set_inline_style(
                    state.scrollbar_thumb,
                    "height",
                    &format!("{:.2}px", m.thumb_extent),
                );
            }
            ScrollAxis::Horizontal => {
                doc.set_inline_style(
                    state.scrollbar_thumb,
                    "left",
                    &format!("{:.2}px", m.thumb_offset),
                );
                doc.set_inline_style(
                    state.scrollbar_thumb,
                    "width",
                    &format!("{:.2}px", m.thumb_extent),
                );
            }
        }
        m
    }
}
