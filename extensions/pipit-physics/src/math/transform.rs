use super::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::ops::Mul;

/// Unit complex rotation, stored directly to avoid losing precision through
/// an angle conversion when crossing a host boundary.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rot2 {
    pub cos: f32,
    pub sin: f32,
}

impl Rot2 {
    pub const IDENTITY: Self = Self { cos: 1.0, sin: 0.0 };

    pub fn radians(angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self { cos, sin }
    }

    pub fn as_radians(self) -> f32 {
        self.sin.atan2(self.cos)
    }

    pub const fn inverse(self) -> Self {
        Self {
            cos: self.cos,
            sin: -self.sin,
        }
    }
}

impl From<f32> for Rot2 {
    fn from(angle: f32) -> Self {
        Self::radians(angle)
    }
}

impl Mul<Vec2> for Rot2 {
    type Output = Vec2;
    fn mul(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.cos, self.sin).rotate(rhs)
    }
}

/// A rotation followed by a translation. Constructors accept radians or a `Rot2`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Isometry2d {
    pub rotation: Rot2,
    pub translation: Vec2,
}

impl Isometry2d {
    pub const IDENTITY: Self = Self::from_translation(Vec2::ZERO);

    pub const fn from_translation(translation: Vec2) -> Self {
        Self {
            rotation: Rot2::IDENTITY,
            translation,
        }
    }

    pub fn from_rotation(rotation: impl Into<Rot2>) -> Self {
        Self::new(Vec2::ZERO, rotation)
    }

    pub fn new(translation: Vec2, rotation: impl Into<Rot2>) -> Self {
        Self {
            translation,
            rotation: rotation.into(),
        }
    }

    pub fn transform_point(&self, point: Vec2) -> Vec2 {
        self.rotation * point + self.translation
    }

    pub fn inverse(&self) -> Self {
        let rotation = self.rotation.inverse();
        Self::new(rotation * -self.translation, rotation)
    }
}

/// Column-major affine map. Unlike a scale/rotation pair, the two basis
/// columns can represent shear introduced by composition.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "[f32; 6]", into = "[f32; 6]")]
pub struct Affine2 {
    pub x_axis: Vec2,
    pub y_axis: Vec2,
    pub translation: Vec2,
}

impl Affine2 {
    pub const IDENTITY: Self = Self::from_translation(Vec2::ZERO);

    pub const fn from_cols(x_axis: Vec2, y_axis: Vec2, translation: Vec2) -> Self {
        Self {
            x_axis,
            y_axis,
            translation,
        }
    }

    pub const fn from_cols_array(&[a, b, c, d, tx, ty]: &[f32; 6]) -> Self {
        Self::from_cols(Vec2::new(a, b), Vec2::new(c, d), Vec2::new(tx, ty))
    }

    pub const fn to_cols_array(&self) -> [f32; 6] {
        [
            self.x_axis.x,
            self.x_axis.y,
            self.y_axis.x,
            self.y_axis.y,
            self.translation.x,
            self.translation.y,
        ]
    }

    pub fn from_scale_angle_translation(scale: Vec2, angle: f32, translation: Vec2) -> Self {
        let x = Vec2::from_angle(angle);
        Self::from_cols(x * scale.x, x.perp() * scale.y, translation)
    }

    pub const fn from_translation(translation: Vec2) -> Self {
        Self::from_cols(Vec2::X, Vec2::Y, translation)
    }

    pub fn from_angle(angle: f32) -> Self {
        Self::from_scale_angle_translation(Vec2::ONE, angle, Vec2::ZERO)
    }

    pub fn transform_point2(&self, point: Vec2) -> Vec2 {
        self.transform_vector2(point) + self.translation
    }

    pub fn transform_vector2(&self, vector: Vec2) -> Vec2 {
        self.x_axis * vector.x + self.y_axis * vector.y
    }

    /// Reject singular maps and inverses that overflow or lose a nonzero
    /// component to underflow. Round only after computing the inverse offset.
    pub fn try_inverse(&self) -> Option<Self> {
        let [a, b, c, d, tx, ty] = self.to_cols_array().map(f64::from);
        let det = a * d - b * c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let numerators = [d, -b, -c, a, c * ty - d * tx, b * tx - a * ty];
        let values = numerators.map(|n| (n / det) as f32);
        numerators
            .into_iter()
            .zip(values)
            .all(|(n, v)| v.is_finite() && (n == 0.0 || v != 0.0))
            .then(|| Self::from(values))
    }

    /// Requires an invertible linear part and a representable inverse.
    /// Use `try_inverse` when either condition is uncertain.
    pub fn inverse(&self) -> Self {
        self.try_inverse().expect("unrepresentable affine inverse")
    }
}

impl From<[f32; 6]> for Affine2 {
    fn from(value: [f32; 6]) -> Self {
        Self::from_cols_array(&value)
    }
}

impl From<Affine2> for [f32; 6] {
    fn from(value: Affine2) -> Self {
        value.to_cols_array()
    }
}

impl Mul for Affine2 {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self::from_cols(
            self.transform_vector2(rhs.x_axis),
            self.transform_vector2(rhs.y_axis),
            self.transform_point2(rhs.translation),
        )
    }
}

/// Local scale, rotation and translation, retaining the full Z channel for
/// depth ordering and the legacy transform snapshot layout.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename = "Transform")]
pub struct Transform2d {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Transform2d {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    pub const fn from_xyz(x: f32, y: f32, z: f32) -> Self {
        Self::from_translation(Vec3::new(x, y, z))
    }

    pub const fn from_translation(translation: Vec3) -> Self {
        Self::IDENTITY.with_translation(translation)
    }

    pub const fn from_rotation(rotation: Quat) -> Self {
        Self::IDENTITY.with_rotation(rotation)
    }

    pub const fn from_scale(scale: Vec3) -> Self {
        Self::IDENTITY.with_scale(scale)
    }

    #[must_use]
    pub const fn with_translation(self, translation: Vec3) -> Self {
        Self {
            translation,
            ..self
        }
    }

    #[must_use]
    pub const fn with_rotation(self, rotation: Quat) -> Self {
        Self { rotation, ..self }
    }

    #[must_use]
    pub const fn with_scale(self, scale: Vec3) -> Self {
        Self { scale, ..self }
    }

    /// Parent times child, matching host TRS composition. A nonuniform parent
    /// scale and rotated child can cause shear. For the exact planar map use
    /// `parent.compute_affine2() * child.compute_affine2()` instead.
    pub fn mul_transform(&self, child: Self) -> Self {
        Self {
            translation: self.transform_point(child.translation),
            rotation: self.rotation * child.rotation,
            scale: self.scale * child.scale,
        }
    }

    pub fn transform_point(&self, point: Vec3) -> Vec3 {
        self.rotation * (self.scale * point) + self.translation
    }

    pub fn right(&self) -> Vec3 {
        self.rotation * Vec3::X
    }

    pub fn up(&self) -> Vec3 {
        self.rotation * Vec3::Y
    }

    pub fn local_z(&self) -> Vec3 {
        self.rotation * Vec3::Z
    }

    /// Transform points at local Z = 0 and project onto XY.
    pub fn compute_affine2(&self) -> Affine2 {
        Affine2::from_cols(
            self.right().truncate() * self.scale.x,
            self.up().truncate() * self.scale.y,
            self.translation.truncate(),
        )
    }
}

impl Mul for Transform2d {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        self.mul_transform(rhs)
    }
}

macro_rules! identity_default {
    ($($t:ty),+) => {
        $(impl Default for $t {
            fn default() -> Self {
                Self::IDENTITY
            }
        })+
    };
}

identity_default!(Quat, Rot2, Isometry2d, Affine2, Transform2d);
