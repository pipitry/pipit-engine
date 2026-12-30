//! Deterministic Q12.20 AABB hitboxes, exact rational contact times, and swept/overlap queries.

use crate::fixed::{point, project, raw};
use crate::{IVec2, Rect, Vec2};

use std::cmp::Ordering;

/// World-space AABB relative to an entity's anchor (independent of render scale or visual rig).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hitbox {
    pub offset: Vec2,
    pub half_size: Vec2,
}

impl Hitbox {
    /// Create a hitbox with explicit anchor offset and half-extents.
    #[inline]
    pub const fn new(offset: Vec2, half_size: Vec2) -> Self {
        Self { offset, half_size }
    }

    /// Create a hitbox centered directly on the entity anchor (`offset == Vec2::ZERO`).
    #[inline]
    pub const fn centered(half_size: Vec2) -> Self {
        Self {
            offset: Vec2::ZERO,
            half_size,
        }
    }

    /// Convert this hitbox at world `position` into Q12.20 integer [`Bounds`].
    #[inline]
    pub fn bounds_at(&self, position: Vec2) -> Bounds {
        Bounds::at(position, self)
    }

    /// World-space floating-point [`Rect`] at `position`.
    #[inline]
    pub fn world_rect(&self, position: Vec2) -> Rect {
        let center = position + self.offset;
        Rect::from_center_half_size(center, self.half_size.max(Vec2::ZERO))
    }
}

/// Inclusive Q12.20 integer axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Bounds {
    pub min: IVec2,
    pub max: IVec2,
}

impl Bounds {
    /// Construct Q12.20 bounds for `hitbox` anchored at world `position`.
    #[inline]
    pub fn at(position: Vec2, hitbox: &Hitbox) -> Self {
        let center = point(position).saturating_add(point(hitbox.offset));
        Self::centered(center, point(hitbox.half_size))
    }

    /// Construct Q12.20 bounds from integer `center` and `half_size`.
    #[inline]
    pub fn centered(center: IVec2, half_size: IVec2) -> Self {
        let size = half_size.max(IVec2::ZERO);
        Self {
            min: center.saturating_sub(size),
            max: center.saturating_add(size),
        }
    }

    /// Quantize a world-space [`Rect`] into Q12.20 bounds.
    #[inline]
    pub fn rect(rect: Rect) -> Self {
        Self {
            min: point(rect.min),
            max: point(rect.max),
        }
    }

    /// Project these bounds back to a world-space [`Rect`].
    #[inline]
    pub fn to_rect(self) -> Rect {
        Rect {
            min: project(self.min),
            max: project(self.max),
        }
    }

    /// Expand this box uniformly on all sides by a non-negative Q12.20 radius.
    #[inline]
    pub fn expanded(self, radius: i32) -> Self {
        let pad = IVec2::splat(radius.max(0));
        Self {
            min: self.min.saturating_sub(pad),
            max: self.max.saturating_add(pad),
        }
    }

    /// Inclusive AABB overlap test (touching edges count as intersecting).
    #[inline]
    pub fn intersects(self, other: Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
    }

    /// Inclusive point containment test.
    #[inline]
    pub fn contains(self, position: IVec2) -> bool {
        self.min.x <= position.x
            && position.x <= self.max.x
            && self.min.y <= position.y
            && position.y <= self.max.y
    }
}

#[derive(serde::Deserialize)]
struct RawFraction {
    num: u32,
    den: u32,
}

/// Exact rational contact fraction in `[0, 1]`.
///
/// Both numerator and denominator are bounded by the difference of two `i32`
/// coordinates (`<= u32::MAX`), so exact cross-multiplication fits in `u64`
/// without overflow or floating-point rounding.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "RawFraction")]
pub struct Fraction {
    num: u32,
    den: u32,
}

impl TryFrom<RawFraction> for Fraction {
    type Error = &'static str;

    fn try_from(raw: RawFraction) -> Result<Self, Self::Error> {
        Self::new(raw.num, raw.den).ok_or("Fraction requires den > 0 and num <= den")
    }
}

impl Fraction {
    /// Start of a segment (`0 / 1`).
    pub const ZERO: Self = Self { num: 0, den: 1 };
    /// End of a segment (`1 / 1`).
    pub const END: Self = Self { num: 1, den: 1 };

    /// Construct a validated rational fraction in `[0, 1]`.
    #[inline]
    pub const fn new(num: u32, den: u32) -> Option<Self> {
        if den > 0 && num <= den {
            Some(Self { num, den })
        } else {
            None
        }
    }

    /// Numerator in `0..=den`.
    #[inline]
    pub const fn num(self) -> u32 {
        self.num
    }

    /// Strictly positive denominator.
    #[inline]
    pub const fn den(self) -> u32 {
        self.den
    }

    /// Exact rational crossing time along a 1D segment from `start` to `end` through `edge`.
    #[inline]
    pub fn crossing(start: i32, end: i32, edge: i32) -> Option<Self> {
        let (num, den) = pipit_core::fixed::crossing(start, end, edge)?;
        Some(Self { num, den })
    }

    /// Exact rational order comparison without floating-point division.
    #[inline]
    pub fn compare(self, other: Self) -> Ordering {
        pipit_core::fixed::compare((self.num, self.den), (other.num, other.den))
    }

    /// Convert to an `f32` ratio in `[0.0, 1.0]`.
    #[inline]
    pub fn value(self) -> f32 {
        self.num as f32 / self.den as f32
    }

    /// Exact integer interpolation between `start` and `end` at this fraction.
    #[inline]
    pub fn interpolate(self, start: i32, end: i32) -> i32 {
        pipit_core::fixed::interpolate(start, end, self.num, self.den)
    }

    /// Exact 2D integer interpolation between `start` and `end` at this fraction.
    #[inline]
    pub fn interpolate_point(self, start: IVec2, end: IVec2) -> IVec2 {
        IVec2::new(
            self.interpolate(start.x, end.x),
            self.interpolate(start.y, end.y),
        )
    }
}

impl PartialEq for Fraction {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.compare(*other).is_eq()
    }
}

impl Eq for Fraction {}

impl PartialOrd for Fraction {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Fraction {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.compare(*other)
    }
}

/// Swept 2D Q12.20 segment expanded by a non-negative Minkowski radius.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: IVec2,
    pub end: IVec2,
    pub radius: i32,
}

impl Segment {
    /// Quantize world-space endpoints and radius into a Q12.20 swept segment.
    #[inline]
    pub fn new(start: Vec2, end: Vec2, radius: f32) -> Self {
        Self {
            start: point(start),
            end: point(end),
            radius: raw(radius).max(0),
        }
    }

    /// Construct directly from Q12.20 integer coordinates and non-negative radius.
    #[inline]
    pub fn from_raw(start: IVec2, end: IVec2, radius: i32) -> Self {
        Self {
            start,
            end,
            radius: radius.max(0),
        }
    }

    /// Conservative bounding box covering the swept segment and its Minkowski radius.
    #[inline]
    pub fn aabb(self) -> Bounds {
        let pad = IVec2::splat(self.radius.max(0));
        Bounds {
            min: self.start.min(self.end).saturating_sub(pad),
            max: self.start.max(self.end).saturating_add(pad),
        }
    }

    /// Clip each axis against `bounds` using pure integer rational arithmetic,
    /// returning the earliest inclusive contact [`Fraction`].
    #[inline]
    pub fn clip(self, bounds: Bounds) -> Option<Fraction> {
        let (num, den) = pipit_core::fixed::Segment {
            start: self.start.to_array(),
            end: self.end.to_array(),
            radius: self.radius,
        }
        .clip(bounds.min.to_array(), bounds.max.to_array())?;
        Some(Fraction { num, den })
    }

    /// Interpolated Q12.20 point along this segment at `fraction`.
    #[inline]
    pub fn point_at(self, fraction: Fraction) -> IVec2 {
        fraction.interpolate_point(self.start, self.end)
    }

    /// Closest surface contact point on `bounds` at `fraction`, projected to world space.
    #[inline]
    pub fn surface(self, bounds: Bounds, fraction: Fraction) -> Vec2 {
        project(self.point_at(fraction).clamp(bounds.min, bounds.max))
    }
}

/// Earliest swept contact returned by generic 2D collision queries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepHit<T> {
    pub target: T,
    pub fraction: Fraction,
    pub point: Vec2,
}

/// Horizontal sweep from `start` by `travel` against a world-space [`Hitbox`] at `position`.
///
/// Uses the exact Q12.20 integer intersection test and returns the non-negative
/// world distance along the travel direction to the first contact.
pub fn sweep_distance(
    start: Vec2,
    travel: f32,
    position: Vec2,
    hitbox: &Hitbox,
    radius: f32,
) -> Option<f32> {
    let begin = point(start);
    let end = begin.x.saturating_add(raw(travel));
    let r = raw(radius).max(0);
    let path = Bounds {
        min: IVec2::new(begin.x.min(end), begin.y).saturating_sub(IVec2::splat(r)),
        max: IVec2::new(begin.x.max(end), begin.y).saturating_add(IVec2::splat(r)),
    };
    if !path.intersects(Bounds::at(position, hitbox)) {
        return None;
    }
    let center = position + hitbox.offset;
    let extent = hitbox.half_size.max(Vec2::ZERO) + Vec2::splat(radius.max(0.0));
    let min_x = center.x - extent.x;
    let max_x = center.x + extent.x;
    Some(if travel >= 0.0 {
        (min_x - start.x).max(0.0)
    } else {
        (start.x - max_x).max(0.0)
    })
}

/// Inclusive world-space AABB overlap test for two anchored [`Hitbox`]es.
#[inline]
pub fn overlaps(position: Vec2, hitbox: &Hitbox, other_position: Vec2, other: &Hitbox) -> bool {
    Bounds::at(position, hitbox).intersects(Bounds::at(other_position, other))
}

/// Earliest contact fraction in `[0.0, 1.0]` for a swept world segment against a [`Rect`].
#[inline]
pub fn segment_fraction(start: Vec2, end: Vec2, bounds: Rect, radius: f32) -> Option<f32> {
    Segment::new(start, end, radius)
        .clip(Bounds::rect(bounds))
        .map(Fraction::value)
}

/// Earliest surface point and world distance for a swept world segment against a [`Rect`].
#[inline]
pub fn segment_hit(start: Vec2, end: Vec2, bounds: Rect, radius: f32) -> Option<(Vec2, f32)> {
    let segment = Segment::new(start, end, radius);
    let bounds = Bounds::rect(bounds);
    let fraction = segment.clip(bounds)?;
    Some((
        segment.surface(bounds, fraction),
        start.distance(end) * fraction.value(),
    ))
}

/// Find the earliest swept contact among `(target, bounds)` candidates.
/// Ties keep the first candidate encountered in iteration order.
pub fn first_sweep_hit<T>(
    segment: Segment,
    candidates: impl IntoIterator<Item = (T, Bounds)>,
) -> Option<SweepHit<T>> {
    first_sweep_hit_ordered(segment, candidates, |_, _| Ordering::Greater)
}

/// Find the earliest swept contact with an explicit deterministic tie-breaker.
/// When two contacts share the exact same [`Fraction`], `tie_break(&candidate, &best)`
/// returning `Ordering::Less` replaces `best`.
pub fn first_sweep_hit_ordered<T>(
    segment: Segment,
    candidates: impl IntoIterator<Item = (T, Bounds)>,
    mut tie_break: impl FnMut(&T, &T) -> Ordering,
) -> Option<SweepHit<T>> {
    let mut best: Option<(T, Bounds, Fraction)> = None;
    for (target, bounds) in candidates {
        let Some(fraction) = segment.clip(bounds) else {
            continue;
        };
        let replace = match &best {
            None => true,
            Some((prev, _, best_fraction)) => match fraction.compare(*best_fraction) {
                Ordering::Less => true,
                Ordering::Equal => tie_break(&target, prev).is_lt(),
                Ordering::Greater => false,
            },
        };
        if replace {
            best = Some((target, bounds, fraction));
        }
    }
    best.map(|(target, bounds, fraction)| SweepHit {
        target,
        fraction,
        point: segment.surface(bounds, fraction),
    })
}

/// Yield every candidate whose [`Bounds`] intersects `query`.
pub fn iter_overlaps<T>(
    query: Bounds,
    candidates: impl IntoIterator<Item = (T, Bounds)>,
) -> impl Iterator<Item = T> {
    candidates
        .into_iter()
        .filter_map(move |(target, bounds)| query.intersects(bounds).then_some(target))
}
