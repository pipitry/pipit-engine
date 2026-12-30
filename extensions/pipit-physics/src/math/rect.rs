use super::Vec2;
use serde::{Deserialize, Serialize};

/// Axis-aligned world rectangle. Containment includes the boundary, even
/// though a rectangle with zero area is considered empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    /// Identity for `union`, distinct from the point at the origin.
    pub const EMPTY: Self = Self {
        min: Vec2::INFINITY,
        max: Vec2::NEG_INFINITY,
    };

    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self::from_corners(Vec2::new(x0, y0), Vec2::new(x1, y1))
    }

    pub const fn from_corners(a: Vec2, b: Vec2) -> Self {
        Self {
            min: Vec2::new(a.x.min(b.x), a.y.min(b.y)),
            max: Vec2::new(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    pub const fn from_center_size(center: Vec2, size: Vec2) -> Self {
        Self::from_center_half_size(center, Vec2::new(size.x * 0.5, size.y * 0.5))
    }

    pub const fn from_center_half_size(center: Vec2, half: Vec2) -> Self {
        assert!(half.x >= 0.0 && half.y >= 0.0, "negative rectangle extent");
        Self {
            min: Vec2::new(center.x - half.x, center.y - half.y),
            max: Vec2::new(center.x + half.x, center.y + half.y),
        }
    }

    pub const fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub const fn height(&self) -> f32 {
        self.max.y - self.min.y
    }

    pub const fn size(&self) -> Vec2 {
        Vec2::new(self.width(), self.height())
    }

    pub const fn half_size(&self) -> Vec2 {
        Vec2::new(self.width() * 0.5, self.height() * 0.5)
    }

    pub const fn center(&self) -> Vec2 {
        Vec2::new(
            (self.min.x + self.max.x) * 0.5,
            (self.min.y + self.max.y) * 0.5,
        )
    }

    pub const fn is_empty(&self) -> bool {
        self.min.x >= self.max.x || self.min.y >= self.max.y
    }

    pub fn contains(&self, point: Vec2) -> bool {
        point.cmpge(self.min).all() && point.cmple(self.max).all()
    }

    // A disjoint axis collapses at the lesser upper bound, not the midpoint.
    fn collapsed(min: Vec2, max: Vec2) -> Self {
        Self {
            min: min.min(max),
            max,
        }
    }

    pub fn intersect(&self, other: Self) -> Self {
        Self::collapsed(self.min.max(other.min), self.max.min(other.max))
    }

    pub fn union(&self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    pub fn union_point(&self, point: Vec2) -> Self {
        self.union(Self {
            min: point,
            max: point,
        })
    }

    pub fn inflate(&self, amount: f32) -> Self {
        Self::collapsed(self.min - amount, self.max + amount)
    }

    pub fn inset(&self, amount: f32) -> Self {
        self.inflate(-amount)
    }

    pub fn with_center(&self, center: Vec2) -> Self {
        if *self == Self::EMPTY {
            Self::EMPTY
        } else {
            Self::from_center_half_size(center, self.half_size())
        }
    }
}
