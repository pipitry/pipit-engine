use serde::{Deserialize, Serialize};
use std::ops::{
    Add, AddAssign, Div, DivAssign, Index, IndexMut, Mul, MulAssign, Neg, Sub, SubAssign,
};

// Keep the four arithmetic families symmetric: vector/vector, vector/scalar,
// scalar/vector and both vector assignment operators.
macro_rules! arithmetic {
    ($op:ident, $method:ident, $assign:ident, $update:ident, $v:ident, $t:ty, $($c:ident),+) => {
        impl $op for $v {
            type Output = Self;
            fn $method(self, rhs: Self) -> Self {
                Self::new($(self.$c.$method(rhs.$c)),+)
            }
        }
        impl $op<$t> for $v {
            type Output = Self;
            fn $method(self, rhs: $t) -> Self {
                self.$method(Self::splat(rhs))
            }
        }
        impl $op<$v> for $t {
            type Output = $v;
            fn $method(self, rhs: $v) -> $v {
                $v::splat(self).$method(rhs)
            }
        }
        impl $assign for $v {
            fn $update(&mut self, rhs: Self) {
                *self = self.$method(rhs);
            }
        }
        impl $assign<$t> for $v {
            fn $update(&mut self, rhs: $t) {
                *self = self.$method(rhs);
            }
        }
    };
}

macro_rules! vector {
    ($v:ident, $t:ty, $n:literal, $wire:literal, [$($c:ident),+] $(, $extra:ident)*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize $(, $extra)*)]
        #[serde(from = $wire, into = $wire)]
        pub struct $v {
            $(pub $c: $t),+
        }

        impl $v {
            pub const ZERO: Self = Self::splat(0 as $t);
            pub const ONE: Self = Self::splat(1 as $t);
            pub const MIN: Self = Self::splat(<$t>::MIN);
            pub const MAX: Self = Self::splat(<$t>::MAX);
            pub const X: Self = Self { x: 1 as $t, ..Self::ZERO };
            pub const Y: Self = Self { y: 1 as $t, ..Self::ZERO };

            pub const fn new($($c: $t),+) -> Self {
                Self { $($c),+ }
            }
            pub const fn splat(value: $t) -> Self {
                Self { $($c: value),+ }
            }
            pub const fn from_array([$($c),+]: [$t; $n]) -> Self {
                Self::new($($c),+)
            }
            pub const fn to_array(self) -> [$t; $n] {
                [$(self.$c),+]
            }
            pub fn min(self, rhs: Self) -> Self {
                Self::new($(self.$c.min(rhs.$c)),+)
            }
            pub fn max(self, rhs: Self) -> Self {
                Self::new($(self.$c.max(rhs.$c)),+)
            }
            pub fn clamp(self, min: Self, max: Self) -> Self {
                self.max(min).min(max)
            }
            pub fn element_sum(self) -> $t {
                self.to_array().into_iter().sum()
            }
        }

        impl From<[$t; $n]> for $v {
            fn from(value: [$t; $n]) -> Self {
                Self::from_array(value)
            }
        }
        impl From<$v> for [$t; $n] {
            fn from(value: $v) -> Self {
                value.to_array()
            }
        }
        impl Index<usize> for $v {
            type Output = $t;
            fn index(&self, index: usize) -> &$t {
                [$(&self.$c),+][index]
            }
        }
        impl IndexMut<usize> for $v {
            fn index_mut(&mut self, index: usize) -> &mut $t {
                &mut *[$(&mut self.$c),+][index]
            }
        }

        arithmetic!(Add, add, AddAssign, add_assign, $v, $t, $($c),+);
        arithmetic!(Sub, sub, SubAssign, sub_assign, $v, $t, $($c),+);
        arithmetic!(Mul, mul, MulAssign, mul_assign, $v, $t, $($c),+);
        arithmetic!(Div, div, DivAssign, div_assign, $v, $t, $($c),+);
    };
}

vector!(Vec2, f32, 2, "[f32; 2]", [x, y]);
vector!(IVec2, i32, 2, "[i32; 2]", [x, y], Eq, Hash);
vector!(UVec2, u32, 2, "[u32; 2]", [x, y], Eq, Hash);
vector!(Vec3, f32, 3, "[f32; 3]", [x, y, z]);
vector!(Vec4, f32, 4, "[f32; 4]", [x, y, z, w]);

macro_rules! signed {
    ($v:ident, $($c:ident),+) => {
        impl Neg for $v {
            type Output = Self;
            fn neg(self) -> Self {
                Self::new($(-self.$c),+)
            }
        }
        impl $v {
            pub const NEG_X: Self = Self { x: -Self::X.x, ..Self::ZERO };
            pub const NEG_Y: Self = Self { y: -Self::Y.y, ..Self::ZERO };

            pub fn abs(self) -> Self {
                Self::new($(self.$c.abs()),+)
            }
            pub fn signum(self) -> Self {
                Self::new($(self.$c.signum()),+)
            }
        }
    };
}

macro_rules! float_vector {
    ($v:ident, $($c:ident),+) => {
        signed!($v, $($c),+);
        impl $v {
            pub const NAN: Self = Self::splat(f32::NAN);
            pub const INFINITY: Self = Self::splat(f32::INFINITY);
            pub const NEG_INFINITY: Self = Self::splat(f32::NEG_INFINITY);

            pub fn dot(self, rhs: Self) -> f32 {
                (self * rhs).element_sum()
            }
            pub fn length_squared(self) -> f32 {
                self.dot(self)
            }
            // Every finite f32 square (including a subnormal's) fits in f64.
            fn wide_length(self) -> f64 {
                self.to_array().into_iter().map(|x| f64::from(x).powi(2)).sum::<f64>().sqrt()
            }
            pub fn length(self) -> f32 {
                self.wide_length() as f32
            }
            pub fn distance_squared(self, rhs: Self) -> f32 {
                (self - rhs).length_squared()
            }
            pub fn distance(self, rhs: Self) -> f32 {
                (self - rhs).length()
            }
            /// Zero and nonfinite inputs yield zero. Use `try_normalize` to detect them.
            pub fn normalize(self) -> Self {
                self.normalize_or_zero()
            }
            pub fn try_normalize(self) -> Option<Self> {
                let len = self.wide_length();
                (len.is_finite() && len > 0.0).then(|| {
                    Self::new($((f64::from(self.$c) / len) as f32),+)
                })
            }
            pub fn normalize_or_zero(self) -> Self {
                self.try_normalize().unwrap_or(Self::ZERO)
            }
            pub fn clamp_length_max(self, max: f32) -> Self {
                let len = self.wide_length();
                if len > f64::from(max).abs() {
                    let scale = f64::from(max) / len;
                    Self::new($((f64::from(self.$c) * scale) as f32),+)
                } else {
                    self
                }
            }
            pub fn lerp(self, rhs: Self, t: f32) -> Self {
                self * (1.0 - t) + rhs * t
            }
            pub fn is_finite(self) -> bool {
                $(self.$c.is_finite())&&*
            }
            pub fn floor(self) -> Self {
                Self::new($(self.$c.floor()),+)
            }
            pub fn ceil(self) -> Self {
                Self::new($(self.$c.ceil()),+)
            }
            pub fn round(self) -> Self {
                Self::new($(self.$c.round()),+)
            }
            pub fn fract(self) -> Self {
                Self::new($(self.$c.fract()),+)
            }
        }
    };
}

float_vector!(Vec2, x, y);
float_vector!(Vec3, x, y, z);
float_vector!(Vec4, x, y, z, w);
signed!(IVec2, x, y);

impl Vec2 {
    pub fn perp_dot(self, rhs: Self) -> f32 {
        self.x * rhs.y - self.y * rhs.x
    }
    pub const fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }
    pub fn from_angle(angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self::new(cos, sin)
    }
    pub fn to_angle(self) -> f32 {
        self.y.atan2(self.x)
    }
    /// Complex multiplication: a unit `self` rotates `rhs` without scaling it.
    pub fn rotate(self, rhs: Self) -> Self {
        self * rhs.x + self.perp() * rhs.y
    }
    pub const fn extend(self, z: f32) -> Vec3 {
        Vec3::new(self.x, self.y, z)
    }
    pub const fn as_ivec2(self) -> IVec2 {
        IVec2::new(self.x as i32, self.y as i32)
    }
    pub const fn as_uvec2(self) -> UVec2 {
        UVec2::new(self.x as u32, self.y as u32)
    }
}

impl Vec3 {
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);
    pub const NEG_Z: Self = Self::new(0.0, 0.0, -1.0);

    pub const fn truncate(self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }
    pub const fn extend(self, w: f32) -> Vec4 {
        Vec4::new(self.x, self.y, self.z, w)
    }
    pub fn cross(self, rhs: Self) -> Self {
        Self::new(
            self.y * rhs.z - self.z * rhs.y,
            self.z * rhs.x - self.x * rhs.z,
            self.x * rhs.y - self.y * rhs.x,
        )
    }
}

impl Vec4 {
    pub const Z: Self = Self::new(0.0, 0.0, 1.0, 0.0);
    pub const W: Self = Self::new(0.0, 0.0, 0.0, 1.0);

    pub const fn truncate(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }
}

impl UVec2 {
    /// Unsigned negative axes are the wrapping offsets, not signed displacements.
    pub const NEG_X: Self = Self::new(u32::MAX, 0);
    pub const NEG_Y: Self = Self::new(0, u32::MAX);
}

macro_rules! integer_pair {
    ($v:ident, $t:ty) => {
        impl $v {
            pub const fn as_vec2(self) -> Vec2 {
                Vec2::new(self.x as f32, self.y as f32)
            }
            pub const fn saturating_add(self, rhs: Self) -> Self {
                Self::new(self.x.saturating_add(rhs.x), self.y.saturating_add(rhs.y))
            }
            pub const fn saturating_sub(self, rhs: Self) -> Self {
                Self::new(self.x.saturating_sub(rhs.x), self.y.saturating_sub(rhs.y))
            }
            pub fn chebyshev_distance(self, rhs: Self) -> u32 {
                self.x.abs_diff(rhs.x).max(self.y.abs_diff(rhs.y))
            }
            /// Saturates at the scalar maximum, even for opposite grid extremes.
            pub fn distance_squared(self, rhs: Self) -> $t {
                let dx = self.x.abs_diff(rhs.x);
                let dy = self.y.abs_diff(rhs.y);
                let sum = dx.saturating_pow(2).saturating_add(dy.saturating_pow(2));
                <$t>::try_from(sum).unwrap_or(<$t>::MAX)
            }
        }
    };
}

integer_pair!(IVec2, i32);
integer_pair!(UVec2, u32);

/// Component mask for grid tests and axis selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BVec2 {
    pub x: bool,
    pub y: bool,
}

impl BVec2 {
    pub const fn all(self) -> bool {
        self.x && self.y
    }
    pub const fn any(self) -> bool {
        self.x || self.y
    }
}

macro_rules! comparisons {
    ($v:ident, $t:ty) => {
        comparisons!($v, $t, cmpeq ==, cmpne !=, cmplt <, cmple <=, cmpgt >, cmpge >=);
    };
    ($v:ident, $t:ty, $($name:ident $op:tt),+) => {
        impl $v {
            $(pub fn $name(self, rhs: Self) -> BVec2 {
                BVec2 { x: self.x $op rhs.x, y: self.y $op rhs.y }
            })+

            pub fn select(mask: BVec2, yes: Self, no: Self) -> Self {
                Self::new(if mask.x { yes.x } else { no.x }, if mask.y { yes.y } else { no.y })
            }
            pub fn min_element(self) -> $t {
                self.x.min(self.y)
            }
            pub fn max_element(self) -> $t {
                self.x.max(self.y)
            }
        }
    };
}

comparisons!(Vec2, f32);
comparisons!(IVec2, i32);
comparisons!(UVec2, u32);
