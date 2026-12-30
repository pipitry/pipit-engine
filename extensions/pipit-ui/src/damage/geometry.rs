use crate::{Bounds, Kind, Surface, UiInstance, css::Affine2D};
use smallvec::SmallVec;

/// Half-open physical [x, y, width, height], like a batch scissor.
pub type DamageRect = [u32; 4];

pub(super) fn transform(q: &UiInstance) -> Affine2D {
    let [a, b, c, d] = q.linear;
    let [tx, ty] = q.translation;
    Affine2D::from_array([a, b, c, d, tx, ty])
}

// uiVertex adds the local corner before transforming it; Bounds::world
// transforms the origin first. Bound the absolute operands, not the final
// (possibly cancelled) result. At 2^16, even 64 f32 epsilons times that
// envelope consume only half of the one-pixel fringe. Reject extreme local
// and world values too, before they can overflow or lose a whole pixel.
pub(super) fn within_pixel_budget(q: &UiInstance, surface: Surface) -> bool {
    const LIMIT: f32 = 65_536.;
    let [x, y, w, h] = q.rect.map(f32::abs);
    let [dx, dy, blur, spread] = q.effect.map(f32::abs);
    let (ox, oy, pad) = if q.kind == Kind::Shadow as u32 && q.flags == 0 {
        (dx, dy, blur + spread)
    } else if q.kind == Kind::Glyph as u32 {
        (0., 0., dx)
    } else {
        (0., 0., q.radius.into_iter().fold(0., f32::max))
    };
    let u = x + w + ox + 2. * pad;
    let v = y + h + oy + 2. * pad;
    let [a, b, c, d] = q.linear.map(f32::abs);
    let [tx, ty] = q.translation.map(f32::abs);
    let [l, t, cw, ch] = q.clip_rect.map(f32::abs);
    let [sx, sy] = surface.scale();
    let safe = |n: f32, scale: f32| n <= LIMIT && n * scale <= LIMIT;
    u <= LIMIT
        && v <= LIMIT
        && safe(a * u + c * v + tx, sx)
        && safe(b * u + d * v + ty, sy)
        && safe(l + cw, sx)
        && safe(t + ch, sy)
        && surface.physical.into_iter().all(|n| n <= LIMIT as u32)
}

/// Mirror uiVertex in shaders/ui.slang, *before* applying the affine. Inset
/// shadows stay inside the panel; outline/border geometry is already final.
/// Round out after world clipping, then add one physical pixel for AA.
pub fn instance_damage_rect(q: &UiInstance, surface: Surface) -> Option<DamageRect> {
    let [pw, ph] = surface.physical;
    if !within_pixel_budget(q, surface) {
        return nonempty([0, 0, pw, ph]);
    }
    let mut local = Bounds(q.rect);
    if q.kind == Kind::Shadow as u32 && q.flags == 0 {
        let [dx, dy, blur, spread] = q.effect;
        local = local.expand(dx, dy, blur + spread);
    } else if q.kind == Kind::Glyph as u32 {
        local = local.expand(0., 0., q.effect[0]);
    }
    let world = local.world(transform(q));
    if !world.0.into_iter().chain(q.clip_rect).all(f32::is_finite) {
        return nonempty([0, 0, pw, ph]);
    }
    let visible = world.intersection(Bounds(q.clip_rect))?;
    let [x, y, w, h] = nonempty(surface.scissor(visible))?;
    let left = x.saturating_sub(1);
    let top = y.saturating_sub(1);
    let right = (x + w).saturating_add(1).min(pw);
    let bottom = (y + h).saturating_add(1).min(ph);
    Some([left, top, right - left, bottom - top])
}

pub(super) fn nonempty(rect: DamageRect) -> Option<DamageRect> {
    (rect[2] != 0 && rect[3] != 0).then_some(rect)
}

pub(super) fn area([_, _, w, h]: DamageRect) -> u64 {
    u64::from(w) * u64::from(h)
}

pub(super) fn edges([x, y, w, h]: DamageRect) -> [u32; 4] {
    [x, y, x.saturating_add(w), y.saturating_add(h)]
}

pub(super) fn intersection(a: DamageRect, b: DamageRect) -> Option<DamageRect> {
    let [l, t, r, d] = edges(a);
    let [x, y, u, v] = edges(b);
    let (x, y) = (l.max(x), t.max(y));
    nonempty([x, y, r.min(u).saturating_sub(x), d.min(v).saturating_sub(y)])
}

fn union(a: DamageRect, b: DamageRect) -> DamageRect {
    let [l, t, r, d] = edges(a);
    let [x, y, u, v] = edges(b);
    let (x, y) = (l.min(x), t.min(y));
    [x, y, r.max(u) - x, d.max(v) - y]
}

fn adjacent(a: DamageRect, b: DamageRect) -> bool {
    let [l, t, r, d] = edges(a);
    let [x, y, u, v] = edges(b);
    (l <= u && x <= r && t < v && y < d) || (l < u && x < r && t <= v && y <= d)
}

/// Invariant: at most four disjoint scissors. Merging may create a *new*
/// overlap, so recheck even rectangles examined before the last merge.
#[derive(Default)]
pub(super) struct DamageSet(pub SmallVec<[DamageRect; 4]>);

impl DamageSet {
    pub fn add(&mut self, mut rect: DamageRect) {
        loop {
            if let Some(i) = self.0.iter().position(|&r| adjacent(r, rect)) {
                rect = union(rect, self.0.swap_remove(i));
            } else if self.0.len() < 4 {
                self.0.push(rect);
                return;
            } else {
                // The fifth disjoint rect: merge the least costly pair of all
                // five, not necessarily the latest one. No heap scratch space.
                let all = [self.0[0], self.0[1], self.0[2], self.0[3], rect];
                let mut best = (u64::MAX, 0, 1);
                for (i, &a) in all.iter().enumerate() {
                    for (j, &b) in all.iter().enumerate().skip(i + 1) {
                        best = best.min((area(union(a, b)) - area(a) - area(b), i, j));
                    }
                }
                let (_, i, j) = best;
                if j == 4 {
                    self.0.swap_remove(i);
                } else {
                    self.0[i] = rect;
                    self.0.swap_remove(j);
                }
                rect = union(all[i], all[j]);
            }
        }
    }
}
