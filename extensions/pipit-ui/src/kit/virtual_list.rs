//! Viewport-windowed [`VirtualList`] preventing O(N) DOM explosion on huge lists (e.g. OSS licenses).

use crate::dom::{Document, NodeId};
use std::collections::{BTreeMap, HashSet};

/// Fixed-height viewport window parameters for [`VirtualList::sync`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VirtualListMetrics {
    pub total_count: usize,
    pub item_height: f32,
    pub viewport_height: f32,
    pub overscan: usize,
}

/// Computed visible window `[start, end)` and spacer geometry for a virtualized list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VirtualRange {
    pub start: usize,
    pub end: usize,
    pub top_spacer_px: f32,
    pub bottom_spacer_px: f32,
    pub total_height_px: f32,
    pub clamped_scroll_px: f32,
}

impl VirtualRange {
    pub fn mounted_len(self) -> usize {
        self.end.saturating_sub(self.start)
    }
}

/// Retained DOM handles and mounted visible-window map for [`VirtualList`].
pub struct VirtualListState<S> {
    pub viewport: NodeId,
    pub top_spacer: NodeId,
    pub items_container: NodeId,
    pub bottom_spacer: NodeId,
    pub last_range: VirtualRange,
    mounted: BTreeMap<usize, (NodeId, S)>,
}

impl<S> VirtualListState<S> {
    pub fn mounted_count(&self) -> usize {
        self.mounted.len()
    }

    pub fn mounted_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.mounted.keys().copied()
    }

    pub fn get(&self, index: usize) -> Option<(NodeId, &S)> {
        self.mounted.get(&index).map(|(n, s)| (*n, s))
    }

    pub fn get_mut(&mut self, index: usize) -> Option<(NodeId, &mut S)> {
        self.mounted.get_mut(&index).map(|(n, s)| (*n, s))
    }

    pub fn clear(&mut self, doc: &mut Document) {
        for (_, (node, _)) in std::mem::take(&mut self.mounted) {
            doc.remove_node(node);
        }
        self.last_range = VirtualRange::default();
    }
}

/// Viewport-windowed list renderer that only mounts visible items plus `overscan`.
pub struct VirtualList;

fn mount_spacer(doc: &mut Document, viewport: NodeId, class: &str) -> NodeId {
    let spacer = crate::kit::create_kit_element(doc, viewport, "div", class, None);
    doc.set_inline_style(spacer, "flex-shrink", "0");
    doc.set_inline_style(spacer, "height", "0px");
    spacer
}

impl VirtualList {
    pub fn mount<S>(doc: &mut Document, parent: NodeId, id: Option<&str>) -> VirtualListState<S> {
        let viewport =
            crate::kit::create_kit_element(doc, parent, "div", "kit-virtual-viewport", id);
        doc.set_inline_style(viewport, "overflow-y", "scroll");
        doc.set_inline_style(viewport, "overflow-x", "hidden");
        doc.set_inline_style(viewport, "display", "flex");
        doc.set_inline_style(viewport, "flex-direction", "column");

        let top_spacer = mount_spacer(doc, viewport, "kit-virtual-spacer-top");
        let items_container =
            crate::kit::create_kit_element(doc, viewport, "div", "kit-virtual-items", None);
        doc.set_inline_style(items_container, "display", "flex");
        doc.set_inline_style(items_container, "flex-direction", "column");
        doc.set_inline_style(items_container, "flex-shrink", "0");
        let bottom_spacer = mount_spacer(doc, viewport, "kit-virtual-spacer-bottom");

        VirtualListState {
            viewport,
            top_spacer,
            items_container,
            bottom_spacer,
            last_range: VirtualRange::default(),
            mounted: BTreeMap::new(),
        }
    }

    /// Compute the exact visible + overscan range for fixed-height items.
    pub fn compute_range(
        total_count: usize,
        item_height: f32,
        scroll_offset: f32,
        viewport_height: f32,
        overscan: usize,
    ) -> VirtualRange {
        let item_h = if item_height.is_finite() && item_height > 0.0 {
            item_height
        } else {
            1.0
        };
        let vp_h = if viewport_height.is_finite() && viewport_height > 0.0 {
            viewport_height
        } else {
            0.0
        };
        let total_height_px = total_count as f32 * item_h;
        if total_count == 0 {
            return VirtualRange::default();
        }
        let max_scroll = (total_height_px - vp_h).max(0.0);
        let clamped_scroll_px = if scroll_offset.is_finite() {
            scroll_offset.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let first_visible = (clamped_scroll_px / item_h).floor().max(0.0) as usize;
        let visible_end =
            (((clamped_scroll_px + vp_h) / item_h).ceil().max(0.0) as usize).min(total_count);
        let start = first_visible.saturating_sub(overscan).min(total_count);
        let end = visible_end.saturating_add(overscan).min(total_count);
        let top_spacer_px = start as f32 * item_h;
        let bottom_spacer_px = (total_count.saturating_sub(end)) as f32 * item_h;
        VirtualRange {
            start,
            end,
            top_spacer_px,
            bottom_spacer_px,
            total_height_px,
            clamped_scroll_px,
        }
    }

    /// Compute the exact visible + overscan range for variable-height items (e.g. expanded license entries).
    pub fn compute_variable_range(
        item_heights: &[f32],
        scroll_offset: f32,
        viewport_height: f32,
        overscan: usize,
    ) -> VirtualRange {
        let total_count = item_heights.len();
        if total_count == 0 {
            return VirtualRange::default();
        }
        let vp_h = if viewport_height.is_finite() && viewport_height > 0.0 {
            viewport_height
        } else {
            0.0
        };
        let mut offsets = Vec::with_capacity(total_count + 1);
        offsets.push(0.0f32);
        let mut total = 0.0f32;
        for &h in item_heights {
            let safe_h = if h.is_finite() && h > 0.0 { h } else { 0.0 };
            total += safe_h;
            offsets.push(total);
        }
        let max_scroll = (total - vp_h).max(0.0);
        let clamped_scroll_px = if scroll_offset.is_finite() {
            scroll_offset.clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let view_bottom = clamped_scroll_px + vp_h;
        let first_visible = if clamped_scroll_px <= 0.0 || total <= 0.0 {
            0
        } else {
            offsets
                .partition_point(|&y| y <= clamped_scroll_px)
                .saturating_sub(1)
                .min(total_count.saturating_sub(1))
        };
        let visible_end = offsets
            .partition_point(|&y| y < view_bottom)
            .clamp(first_visible + 1, total_count);
        let start = first_visible.saturating_sub(overscan);
        let end = visible_end.saturating_add(overscan).min(total_count);
        let top_spacer_px = offsets[start];
        let bottom_spacer_px = (total - offsets[end]).max(0.0);
        VirtualRange {
            start,
            end,
            top_spacer_px,
            bottom_spacer_px,
            total_height_px: total,
            clamped_scroll_px,
        }
    }

    /// Synchronize mounted DOM nodes to the fixed-height visible window, reusing overlapping rows.
    pub fn sync<S>(
        doc: &mut Document,
        state: &mut VirtualListState<S>,
        metrics: VirtualListMetrics,
        mount_item: impl FnMut(&mut Document, NodeId, usize) -> (NodeId, S),
        patch_item: impl FnMut(&mut Document, usize, NodeId, &mut S),
    ) -> VirtualRange {
        let range = Self::compute_range(
            metrics.total_count,
            metrics.item_height,
            doc.scroll_offset(state.viewport)[1],
            metrics.viewport_height,
            metrics.overscan,
        );
        Self::apply_range(doc, state, range, mount_item, patch_item)
    }

    /// Synchronize mounted DOM nodes to a variable-height visible window, reusing overlapping rows.
    pub fn sync_variable<S>(
        doc: &mut Document,
        state: &mut VirtualListState<S>,
        item_heights: &[f32],
        viewport_height: f32,
        overscan: usize,
        mount_item: impl FnMut(&mut Document, NodeId, usize) -> (NodeId, S),
        patch_item: impl FnMut(&mut Document, usize, NodeId, &mut S),
    ) -> VirtualRange {
        let range = Self::compute_variable_range(
            item_heights,
            doc.scroll_offset(state.viewport)[1],
            viewport_height,
            overscan,
        );
        Self::apply_range(doc, state, range, mount_item, patch_item)
    }

    /// Update scroll offset (clamped on next sync) and synchronize DOM viewport scroll.
    pub fn set_scroll_offset<S>(doc: &mut Document, state: &mut VirtualListState<S>, offset: f32) {
        if offset.is_finite() {
            doc.set_scroll_offset(state.viewport, [0.0, offset]);
        }
    }

    fn apply_range<S>(
        doc: &mut Document,
        state: &mut VirtualListState<S>,
        range: VirtualRange,
        mut mount_item: impl FnMut(&mut Document, NodeId, usize) -> (NodeId, S),
        mut patch_item: impl FnMut(&mut Document, usize, NodeId, &mut S),
    ) -> VirtualRange {
        doc.set_inline_style(
            state.top_spacer,
            "height",
            &format!("{:.2}px", range.top_spacer_px),
        );
        doc.set_inline_style(
            state.bottom_spacer,
            "height",
            &format!("{:.2}px", range.bottom_spacer_px),
        );

        let keep: HashSet<usize> = (range.start..range.end).collect();
        let to_remove: Vec<usize> = state
            .mounted
            .keys()
            .copied()
            .filter(|idx| !keep.contains(idx))
            .collect();
        for idx in to_remove {
            if let Some((node, _)) = state.mounted.remove(&idx) {
                doc.remove_node(node);
            }
        }

        let mut ordered_nodes = Vec::with_capacity(range.mounted_len());
        for idx in range.start..range.end {
            let entry = state
                .mounted
                .entry(idx)
                .or_insert_with(|| mount_item(doc, state.items_container, idx));
            patch_item(doc, idx, entry.0, &mut entry.1);
            ordered_nodes.push(entry.0);
        }
        doc.reorder_children(state.items_container, &ordered_nodes)
            .expect("rows must mount unique direct children");
        doc.set_scroll_offset(state.viewport, [0.0, range.clamped_scroll_px]);
        state.last_range = range;
        range
    }
}
