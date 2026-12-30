use super::{
    DamageRect, UiSegment,
    geometry::{area, edges, intersection, nonempty, transform, within_pixel_budget},
};
use crate::{Bounds, Frame, Kind, Surface, Texture, UiInstance};

/// An exact, disjoint partition of the uncovered part of a physical target.
#[derive(Debug, Clone, PartialEq)]
pub struct VisibleStrips {
    pub strips: Vec<DamageRect>,
    /// Fraction of target pixels hidden, counting overlapping occluders once.
    /// Zero for a zero-area target.
    pub occluded_ratio: f32,
}

/// Return at most four non-empty strips: top, bottom, left and right. The
/// sides span only the vertical intersection, never the top/bottom corners.
pub fn subtract_occluder(target: DamageRect, occluder: DamageRect) -> VisibleStrips {
    compute_visible_strips(target, &[occluder])
}

/// Subtract a union of occluders; the order affects partitioning, not coverage.
pub fn compute_visible_strips(target: DamageRect, occluders: &[DamageRect]) -> VisibleStrips {
    let mut strips = Vec::new();
    let mut next = Vec::new();
    if let Some(rect) = nonempty(target) {
        strips.push(rect);
    }
    for &cover in occluders {
        if strips.is_empty() {
            break;
        }
        for rect in strips.drain(..) {
            let Some(cut) = intersection(rect, cover) else {
                next.push(rect);
                continue;
            };
            let [l, t, r, b] = edges(rect);
            let [x, y, u, v] = edges(cut);
            next.extend(
                [
                    [l, t, rect[2], y - t],
                    [l, v, rect[2], b - v],
                    [l, y, x - l, cut[3]],
                    [u, y, r - u, cut[3]],
                ]
                .into_iter()
                .filter_map(nonempty),
            );
        }
        std::mem::swap(&mut strips, &mut next);
    }
    let total = area(target);
    let visible: u64 = strips.iter().copied().map(area).sum();
    let occluded_ratio = ((total - visible) as f64 / total.max(1) as f64) as f32;
    VisibleStrips {
        strips,
        occluded_ratio,
    }
}

/// Collect only solid panels above a slot, in the same surface coordinate
/// space. Clear before processing a new frame or a different surface.
pub struct OccluderMap {
    alpha_threshold: f32,
    rects: Vec<DamageRect>,
}

impl Default for OccluderMap {
    fn default() -> Self {
        Self::new(1.)
    }
}

impl OccluderMap {
    /// Default 1.0 requires fully opaque pixels. Lowering this explicitly
    /// opts into approximate occlusion for translucent backgrounds.
    pub fn new(alpha_threshold: f32) -> Self {
        Self {
            alpha_threshold: if (0.0..=1.0).contains(&alpha_threshold) {
                alpha_threshold
            } else {
                1.
            },
            rects: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn rects(&self) -> &[DamageRect] {
        &self.rects
    }

    pub fn extend(&mut self, frame: &Frame<'_>, segment: &UiSegment) {
        for batch in &frame.batches[segment.batch_range.clone()] {
            if batch.texture != Texture::Solid {
                continue;
            }
            for item in &frame.instances[batch.instances.clone()] {
                if let Some(inner) = self.inner_rect(item, frame.surface)
                    && let Some(visible) = intersection(inner, batch.scissor)
                {
                    self.rects.push(visible);
                }
            }
        }
    }

    pub fn visible_strips(&self, target: DamageRect) -> VisibleStrips {
        compute_visible_strips(target, &self.rects)
    }

    /// Round IN, never use the outward-rounded damage scissor for occlusion.
    /// Reject even a tiny shear. Negative axis scales (reflections) are safe.
    pub fn inner_rect(&self, q: &UiInstance, surface: Surface) -> Option<DamageRect> {
        if q.kind != Kind::Panel as u32
            || q.flags != 0
            || q.linear[1] != 0.
            || q.linear[2] != 0.
            || q.color[3] <= 0.
            || q.color[3] > 1.
            || q.color[3] < self.alpha_threshold
            || !within_pixel_budget(q, surface)
            || !q
                .color
                .into_iter()
                .chain(q.linear)
                .chain(q.translation)
                .chain(q.rect)
                .chain(q.radius)
                .chain(q.clip_rect)
                .all(f32::is_finite)
        {
            return None;
        }
        // ui.slang clamps fwidth to 1e-5 local units. Reserve half of the
        // one-pixel inset for rounding (within_pixel_budget), even under reflection.
        let scale @ [sx, sy] = surface.scale();
        let magnification = (q.linear[0].abs() * sx).max(q.linear[3].abs() * sy);
        if 0.5 * 1e-5 * magnification >= 0.5 {
            return None;
        }
        let radius = q.radius.into_iter().fold(0., f32::max);
        let world = Bounds(q.rect).expand(0., 0., -radius).world(transform(q));
        let [x, y, w, h] = world.scaled(scale).0;
        // Keep the AA fringe, including around fractional edges, in the visible
        // region. The shader's world clip is a hard discard, not another fringe.
        let inner = Bounds([x + 1., y + 1., w - 2., h - 2.]);
        let clip = Bounds(q.clip_rect).scaled(scale);
        let [l, t, w, h] = inner.intersection(clip)?.0;
        let [pw, ph] = surface.physical;
        let left = l.ceil() as u32;
        let top = t.ceil() as u32;
        let right = ((l + w).floor() as u32).min(pw);
        let bottom = ((t + h).floor() as u32).min(ph);
        nonempty([
            left,
            top,
            right.saturating_sub(left),
            bottom.saturating_sub(top),
        ])
    }
}
