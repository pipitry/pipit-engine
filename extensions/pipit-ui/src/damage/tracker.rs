use super::{
    DamageRect, UiSegment,
    geometry::{DamageSet, area},
    instance_damage_rect,
};
use crate::{
    Batch, Frame, Surface, Texture, UiInstance,
    dom::{CanvasSlotInfo, NodeId},
};
use smallvec::SmallVec;
use std::collections::HashMap;

/// Damage is relative to the last observation of this layer. Clear each partial
/// scissor, then replay ALL intersecting draws in order, including baked slots.
#[derive(Clone, Debug, PartialEq)]
pub enum SegmentDiff {
    Unchanged,
    Partial {
        /// Disjoint, physical, at most four. Includes both old and new pixels.
        rects: SmallVec<[DamageRect; 4]>,
        /// Area actually repainted (including merge padding) / surface area.
        dirty_ratio: f32,
    },
    Full,
}

impl SegmentDiff {
    pub fn dirty_ratio(&self) -> f32 {
        match self {
            Self::Unchanged => 0.,
            Self::Partial { dirty_ratio, .. } => *dirty_ratio,
            Self::Full => 1.,
        }
    }
}

// Do not include absolute offsets: earlier dynamic layers can grow or shrink.
#[derive(Clone, Copy, PartialEq, Eq)]
struct BatchKey {
    texture: Texture,
    scissor: DamageRect,
    start: usize,
    end: usize,
}

fn keys(batches: &[Batch]) -> impl DoubleEndedIterator<Item = BatchKey> + Clone {
    let base = batches.first().map_or(0, |batch| batch.instances.start);
    batches.iter().map(move |batch| BatchKey {
        texture: batch.texture,
        scissor: batch.scissor,
        start: batch.instances.start - base,
        end: batch.instances.end - base,
    })
}

struct BakedSlot {
    node: NodeId,
    before_instance: usize,
    geometry: Option<CanvasSlotInfo>,
}

fn baked<'a>(
    frame: &'a Frame<'_>,
    segment: &'a UiSegment,
) -> impl Iterator<Item = (NodeId, usize, Option<&'a CanvasSlotInfo>)> {
    frame.slot_breaks[segment.static_breaks.clone()]
        .iter()
        .map(|slot| {
            let at = frame
                .batches
                .get(slot.before_batch)
                .map_or(frame.instances.len(), |batch| batch.instances.start);
            let geometry = frame.canvas_slots.iter().find(|s| s.node == slot.node);
            (slot.node, at - segment.instance_range.start, geometry)
        })
}

/// Per retained layer, not per whole frame. Use fresh segments from the given
/// frame. The first observation is Full; subsequent identical observations do
/// not allocate, even if other layers changed or Frame::dirty is set.
pub struct SegmentDamageTracker {
    full_threshold: f32,
    stamp: Option<(Surface, u64)>,
    batches: Vec<BatchKey>,
    instances: Vec<UiInstance>,
    slots: Vec<BakedSlot>,
    glyphs: GlyphPixels,
}

impl Default for SegmentDamageTracker {
    fn default() -> Self {
        Self::new(0.5)
    }
}

impl SegmentDamageTracker {
    /// Promote damage at or above this fraction of the physical surface.
    pub fn new(full_threshold: f32) -> Self {
        Self {
            full_threshold: if (0.0..=1.0).contains(&full_threshold) {
                full_threshold
            } else {
                0.5
            },
            stamp: None,
            batches: Vec::new(),
            instances: Vec::new(),
            slots: Vec::new(),
            glyphs: GlyphPixels::default(),
        }
    }

    /// Force a fresh baseline after a missed frame, emitter switch or lost cache.
    pub fn reset(&mut self) {
        self.stamp = None;
    }

    /// For immutable image IDs and baked content. Tracks batch bindings, R8
    /// glyph texels, and baked slot placement independently of host resources.
    pub fn diff(&mut self, frame: &Frame<'_>, segment: &UiSegment) -> SegmentDiff {
        self.diff_with_revision(frame, segment, 0)
    }

    /// Change the revision when a host texture is replaced in place, or the
    /// content of a baked slot changes without changing its node or geometry.
    pub fn diff_with_revision(
        &mut self,
        frame: &Frame<'_>,
        segment: &UiSegment,
        revision: u64,
    ) -> SegmentDiff {
        let instances = &frame.instances[segment.instance_range.clone()];
        let batches = &frame.batches[segment.batch_range.clone()];
        let stamp = Some((frame.surface, revision));
        let same_slots = baked(frame, segment).eq(self
            .slots
            .iter()
            .map(|s| (s.node, s.before_instance, s.geometry.as_ref())));
        let check_glyphs = !frame.uploads().is_empty() || frame.atlas_size != self.glyphs.size;
        let result = if self.stamp != stamp || !same_slots {
            SegmentDiff::Full
        } else if keys(batches).eq(self.batches.iter().copied())
            && bytemuck::cast_slice::<_, u8>(instances)
                == bytemuck::cast_slice::<_, u8>(&self.instances)
            && (!check_glyphs || self.glyphs.matches(frame))
        {
            return SegmentDiff::Unchanged;
        } else {
            self.changes(frame, batches, instances, check_glyphs)
        };
        if !same_slots {
            self.slots.clear();
            self.slots.extend(
                baked(frame, segment).map(|(node, before_instance, geometry)| BakedSlot {
                    node,
                    before_instance,
                    geometry: geometry.cloned(),
                }),
            );
        }
        self.stamp = stamp;
        self.instances.clear();
        self.instances.extend_from_slice(instances);
        self.batches.clear();
        self.batches.extend(keys(batches));
        self.glyphs.capture(frame, batches);
        result
    }

    fn changes(
        &self,
        frame: &Frame<'_>,
        batches: &[Batch],
        instances: &[UiInstance],
        check_glyphs: bool,
    ) -> SegmentDiff {
        // Compare actual draw bindings per instance on the slow path. This also
        // handles splitting/coalescing batches around an insertion or removal.
        let old = draws(&self.instances, self.batches.iter().copied());
        let new = draws(instances, keys(batches));
        let same = |(a, b): (Draw, Draw)| {
            a.texture == b.texture
                && a.scissor == b.scissor
                && bytemuck::bytes_of(a.item) == bytemuck::bytes_of(b.item)
                && (!check_glyphs || a.texture != Texture::R8 || self.glyphs.same(frame, b.item))
        };
        // Trim the common suffix first so a caret insertion need not repaint
        // every subsequent draw. Keep comparing aligned pairs for sparse edits.
        // Never shift a suffix across a baked slot (it could change Z order).
        let suffix = if self.slots.is_empty() && instances.len() != self.instances.len() {
            old.clone()
                .rev()
                .zip(new.clone().rev())
                .take_while(|&pair| same(pair))
                .count()
        } else {
            0
        };
        let mut old = old.take(self.instances.len() - suffix);
        let mut new = new.take(instances.len() - suffix);
        let mut set = DamageSet::default();
        let mut changed = 0;
        loop {
            let pair = (old.next(), new.next());
            match pair {
                (None, None) => break,
                (Some(a), Some(b)) if same((a, b)) => continue,
                _ => {}
            }
            changed += 1;
            // Bound the cost of processing widespread structural churn.
            if changed > 256 {
                return SegmentDiff::Full;
            }
            for draw in pair.0.into_iter().chain(pair.1) {
                if let Some(rect) = instance_damage_rect(draw.item, frame.surface) {
                    set.add(rect);
                }
            }
        }
        if set.0.is_empty() {
            return SegmentDiff::Unchanged;
        }
        let pixels: u64 = set.0.iter().copied().map(area).sum();
        let [w, h] = frame.surface.physical;
        let ratio = (pixels as f64 / area([0, 0, w, h]) as f64) as f32;
        if ratio >= self.full_threshold {
            SegmentDiff::Full
        } else {
            SegmentDiff::Partial {
                rects: set.0,
                dirty_ratio: ratio,
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Draw<'a> {
    texture: Texture,
    scissor: DamageRect,
    item: &'a UiInstance,
}

fn draws<'a>(
    instances: &'a [UiInstance],
    batches: impl DoubleEndedIterator<Item = BatchKey> + Clone + 'a,
) -> impl DoubleEndedIterator<Item = Draw<'a>> + Clone {
    batches.flat_map(move |key| {
        instances[key.start..key.end].iter().map(move |item| Draw {
            texture: key.texture,
            scissor: key.scissor,
            item,
        })
    })
}

// Equal UVs can refer to different ink after an atlas eviction. Keep only the
// sampled regions, once per distinct glyph, not a full atlas per UI segment.
#[derive(Default)]
struct GlyphPixels {
    size: [u32; 2],
    offsets: HashMap<DamageRect, usize>,
    pixels: Vec<u8>,
}

impl GlyphPixels {
    fn capture(&mut self, frame: &Frame<'_>, batches: &[Batch]) {
        self.size = frame.atlas_size;
        self.offsets.clear();
        self.pixels.clear();
        for batch in batches.iter().filter(|b| b.texture == Texture::R8) {
            for q in &frame.instances[batch.instances.clone()] {
                let rect = texels(q, self.size);
                self.offsets.entry(rect).or_insert_with(|| {
                    let offset = self.pixels.len();
                    for row in rows(frame, rect) {
                        self.pixels.extend_from_slice(row);
                    }
                    offset
                });
            }
        }
    }

    fn same(&self, frame: &Frame<'_>, q: &UiInstance) -> bool {
        let rect = texels(q, self.size);
        self.size == frame.atlas_size
            && self
                .offsets
                .get(&rect)
                .is_some_and(|&offset| self.equal_rows(frame, rect, offset))
    }

    fn matches(&self, frame: &Frame<'_>) -> bool {
        self.offsets.is_empty()
            || (self.size == frame.atlas_size
                && self
                    .offsets
                    .iter()
                    .all(|(&rect, &offset)| self.equal_rows(frame, rect, offset)))
    }

    fn equal_rows(&self, frame: &Frame<'_>, rect: DamageRect, mut offset: usize) -> bool {
        rows(frame, rect).all(|row| {
            let end = offset + row.len();
            let equal = row == &self.pixels[offset..end];
            offset = end;
            equal
        })
    }
}

fn texels(q: &UiInstance, [w, h]: [u32; 2]) -> DamageRect {
    let [u, v, r, b] = q.uv;
    let x = |s: f32| ((s * w as f32).round() as u32).min(w);
    let y = |s: f32| ((s * h as f32).round() as u32).min(h);
    [
        x(u),
        y(v),
        x(r).saturating_sub(x(u)),
        y(b).saturating_sub(y(v)),
    ]
}

fn rows<'a>(frame: &'a Frame<'_>, [x, y, w, h]: DamageRect) -> impl Iterator<Item = &'a [u8]> {
    frame
        .atlas_pixels
        .chunks_exact(frame.atlas_size[0] as usize)
        .skip(y as usize)
        .take(h as usize)
        .map(move |row| &row[x as usize..(x + w) as usize])
}
