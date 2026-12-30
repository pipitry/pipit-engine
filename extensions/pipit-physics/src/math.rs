//! Native primitives with feature-independent type identities. Angles are in radians.
//!
//! The crate-root vector aliases follow the active physics host. Use `into_physics`
//! and `from_physics` at that boundary, even in builds without a legacy host.

mod quat;
mod rect;
mod transform;
mod vector;

pub use quat::Quat;
pub use rect::Rect;
pub use transform::{Affine2, Isometry2d, Rot2, Transform2d};
pub use vector::{BVec2, IVec2, UVec2, Vec2, Vec3, Vec4};

macro_rules! physics_pair {
    ($name:ident) => {
        impl $name {
            /// Copy both coordinates to the active physics API, without changing units.
            pub const fn into_physics(self) -> crate::$name {
                crate::$name::new(self.x, self.y)
            }

            /// Read both coordinates from the active physics API, without changing units.
            pub const fn from_physics(value: crate::$name) -> Self {
                Self::new(value.x, value.y)
            }
        }
    };
}

physics_pair!(Vec2);
physics_pair!(IVec2);

impl Rect {
    /// Preserve even empty and inverted bounds across the host boundary.
    pub const fn into_physics(self) -> crate::Rect {
        crate::Rect {
            min: self.min.into_physics(),
            max: self.max.into_physics(),
        }
    }

    pub const fn from_physics(value: crate::Rect) -> Self {
        Self {
            min: Vec2::from_physics(value.min),
            max: Vec2::from_physics(value.max),
        }
    }
}

/// Quantize native world coordinates to Q12.20, just like [`crate::point`].
pub fn point(value: Vec2) -> IVec2 {
    IVec2::from_physics(crate::point(value.into_physics()))
}

/// Project native Q12.20 coordinates into world units, just like [`crate::project`].
pub fn project(value: IVec2) -> Vec2 {
    Vec2::from_physics(crate::project(value.into_physics()))
}

impl crate::FixedMotion {
    /// Publish the exact same projection as the legacy host, preserving depth.
    pub fn publish_native(&self, transform: &mut Transform2d) {
        let xy = Vec2::from_physics(crate::project(self.position));
        transform.translation = xy.extend(transform.translation.z);
    }
}
