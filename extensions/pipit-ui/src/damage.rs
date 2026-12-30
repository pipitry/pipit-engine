//! Paint-order analysis for a host-owned, per-layer render cache. No renderer,
//! clock, or document state is consulted. All pixel rectangles are surface-local.
//!
//! Visit [`segment_frame`] in reverse (`segments.iter().rev()`), extending the
//! [`OccluderMap`] with UI layers above each background. Execute in forward
//! paint order. Always consume atlas uploads, even on a cache hit. Keep a
//! tracker and router per retained layer; reset both after a missed frame,
//! failed submission, emitter switch or target loss. Drop disappeared layers.

mod geometry;
mod occlusion;
mod router;
mod tracker;

use crate::{Frame, SlotBreak, dom::NodeId};
use std::ops::Range;

pub use geometry::{DamageRect, instance_damage_rect};
pub use occlusion::{OccluderMap, VisibleStrips, compute_visible_strips, subtract_occluder};
pub use router::{AdaptiveRouter, SegmentDecision, SlotKind, TileBackendHint};
pub use tracker::{SegmentDamageTracker, SegmentDiff};

/// One cacheable layer. All ranges are absolute and half-open in this frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiSegment {
    /// Counts UI layers only, starting at zero.
    pub ordinal: usize,
    pub batch_range: Range<usize>,
    pub instance_range: Range<usize>,
    /// Folded entries of `Frame::slot_breaks`. Replay each before its original
    /// batch (including breaks at `batch_range.end`), not on top of the layer.
    pub static_breaks: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameSegment {
    Ui(UiSegment),
    Slot {
        /// Index into `slot_breaks`, NOT `canvas_slots` (which includes hidden nodes).
        break_index: usize,
        before_batch: usize,
        node: NodeId,
    },
}

/// Split only at actual paint breaks, preserving consecutive and trailing slots.
/// Even an empty, slotless frame has one UI layer, to invalidate old pixels.
pub fn segment_frame(frame: &Frame<'_>) -> Vec<FrameSegment> {
    segment_frame_with_static(frame, |_| false)
}

/// A host may bake selected slots into the surrounding layer. A run containing
/// only baked slots is itself a valid UI layer with empty batch/instance ranges.
pub fn segment_frame_with_static(
    frame: &Frame<'_>,
    mut is_static: impl FnMut(&SlotBreak) -> bool,
) -> Vec<FrameSegment> {
    let mut segments = Vec::with_capacity(2 * frame.slot_breaks.len() + 1);
    let mut ordinal = 0;
    let mut start = 0;
    let mut first_break = 0;
    let boundary = |i: usize| {
        frame
            .batches
            .get(i)
            .map_or(frame.instances.len(), |batch| batch.instances.start)
    };
    for i in 0..=frame.slot_breaks.len() {
        let slot = frame.slot_breaks.get(i);
        if slot.is_some_and(&mut is_static) {
            continue;
        }
        let end = slot.map_or(frame.batches.len(), |s| s.before_batch);
        if start < end || first_break < i || frame.slot_breaks.is_empty() {
            segments.push(FrameSegment::Ui(UiSegment {
                ordinal,
                batch_range: start..end,
                instance_range: boundary(start)..boundary(end),
                static_breaks: first_break..i,
            }));
            ordinal += 1;
        }
        if let Some(&SlotBreak { node, before_batch }) = slot {
            segments.push(FrameSegment::Slot {
                break_index: i,
                before_batch,
                node,
            });
            start = end;
            first_break = i + 1;
        }
    }
    segments
}
