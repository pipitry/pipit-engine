use super::{Vec3, Vec4};
use serde::{Deserialize, Serialize};
use std::ops::Mul;

/// Unit rotation. Construction from raw components and deserialization do not
/// renormalize: stored xyzw components must survive a round trip unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "[f32; 4]", into = "[f32; 4]")]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Quat {
    pub const IDENTITY: Self = Self::from_xyzw(0.0, 0.0, 0.0, 1.0);

    pub const fn from_xyzw(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }

    pub const fn from_array([x, y, z, w]: [f32; 4]) -> Self {
        Self::from_xyzw(x, y, z, w)
    }

    pub const fn to_array(self) -> [f32; 4] {
        [self.x, self.y, self.z, self.w]
    }

    fn components(self) -> Vec4 {
        Vec4::from_array(self.to_array())
    }

    pub fn from_rotation_z(angle: f32) -> Self {
        let (z, w) = (angle * 0.5).sin_cos();
        Self::from_xyzw(0.0, 0.0, z, w)
    }

    /// Signed heading of the rotated X axis projected onto the XY plane.
    pub fn to_rotation_z(self) -> f32 {
        self.mul_vec3(Vec3::X).truncate().to_angle()
    }

    pub fn mul_vec3(self, point: Vec3) -> Vec3 {
        let axis = self.components().truncate();
        let twice_cross = axis.cross(point) * 2.0;
        point + twice_cross * self.w + axis.cross(twice_cross)
    }

    pub fn mul_quat(self, rhs: Self) -> Self {
        let a = self.components().truncate();
        let b = rhs.components().truncate();
        let xyz = a * rhs.w + b * self.w + a.cross(b);
        Self::from_array(xyz.extend(self.w * rhs.w - a.dot(b)).to_array())
    }

    pub const fn conjugate(self) -> Self {
        Self::from_xyzw(-self.x, -self.y, -self.z, self.w)
    }

    /// Inverse of a unit quaternion.
    pub const fn inverse(self) -> Self {
        self.conjugate()
    }

    pub fn length(self) -> f32 {
        self.components().length()
    }

    pub fn try_normalize(self) -> Option<Self> {
        Some(Self::from_array(
            self.components().try_normalize()?.to_array(),
        ))
    }

    /// Zero and nonfinite inputs yield the identity rotation.
    pub fn normalize(self) -> Self {
        self.try_normalize().unwrap_or(Self::IDENTITY)
    }

    /// Shortest-arc spherical interpolation between unit rotations. Near
    /// coincident orientations use normalized linear interpolation instead
    /// of dividing by the sine of a vanishing angle.
    pub fn slerp(self, rhs: Self, t: f32) -> Self {
        let a = self.components();
        let mut b = rhs.components();
        let dot = a.dot(b);
        if dot < 0.0 {
            b = -b;
        }
        let blended = if dot.abs() > 0.9995 {
            a.lerp(b, t)
        } else {
            let angle = dot.abs().acos();
            a * ((1.0 - t) * angle).sin() + b * (t * angle).sin()
        };
        Self::from_array(blended.normalize().to_array())
    }

    pub fn is_finite(self) -> bool {
        self.components().is_finite()
    }
}

impl From<[f32; 4]> for Quat {
    fn from(value: [f32; 4]) -> Self {
        Self::from_array(value)
    }
}

impl From<Quat> for [f32; 4] {
    fn from(value: Quat) -> Self {
        value.to_array()
    }
}

impl Mul<Vec3> for Quat {
    type Output = Vec3;
    fn mul(self, rhs: Vec3) -> Vec3 {
        self.mul_vec3(rhs)
    }
}

impl Mul for Quat {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        self.mul_quat(rhs)
    }
}
