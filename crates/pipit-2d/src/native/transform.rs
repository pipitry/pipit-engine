//! Right-handed XY transforms. Z is additive painter depth, not a scale axis.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Inherited,
    Hidden,
    Visible,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InheritedVisibility(pub bool);

/// Per-view culling result, independent of visibility in the scene hierarchy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewVisibility(pub bool);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform2d {
    pub translation: [f32; 3],
    /// Counterclockwise radians, applied after scaling.
    pub rotation: f32,
    pub scale: [f32; 2],
}

impl Transform2d {
    pub const IDENTITY: Self = Self {
        translation: [0.; 3],
        rotation: 0.,
        scale: [1.; 2],
    };

    pub const fn from_xyz(x: f32, y: f32, z: f32) -> Self {
        Self {
            translation: [x, y, z],
            ..Self::IDENTITY
        }
    }
}

impl Default for Transform2d {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlobalTransform2d {
    linear: [[f32; 2]; 2],
    pub translation: [f32; 3],
    // Rounding can make a singular ancestor's product look invertible.
    singular: bool,
}

impl Default for GlobalTransform2d {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl From<Transform2d> for GlobalTransform2d {
    fn from(local: Transform2d) -> Self {
        let (s, c) = local.rotation.sin_cos();
        let [x, y] = local.scale;
        // Zero scales give zero columns; non-finite inputs invalidate the map.
        Self::from_matrix([[c * x, -s * y], [s * x, c * y]], local.translation)
    }
}

impl GlobalTransform2d {
    pub const IDENTITY: Self = Self {
        linear: [[1., 0.], [0., 1.]],
        translation: [0.; 3],
        singular: false,
    };

    /// Construct a standalone affine map, without any ancestor history.
    pub fn from_matrix(linear: [[f32; 2]; 2], translation: [f32; 3]) -> Self {
        // Products of two finite f32s fit exactly in f64 (at most 48 bits),
        // so equality tests zero determinant without a conditioning cutoff.
        let [[a, b], [c, d]] = linear.map(|row| row.map(f64::from));
        let (ad, bc) = (a * d, b * c);
        Self {
            linear,
            translation,
            singular: ad == bc || !ad.is_finite() || !bc.is_finite(),
        }
    }

    /// Row-major matrix, including any shear introduced by composition.
    pub const fn linear(self) -> [[f32; 2]; 2] {
        self.linear
    }

    fn is_singular(self) -> bool {
        // Translation remains editable, so its finiteness cannot be cached.
        self.singular || !self.translation.into_iter().all(f32::is_finite)
    }

    pub fn mul_transform(self, local: Transform2d) -> Self {
        let rhs = Self::from(local);
        let [x, y, z] = local.translation;
        let [tx, ty] = self.transform_point([x, y]);
        let mut result = Self::from_matrix(
            self.mul_linear(rhs.linear),
            [tx, ty, self.translation[2] + z],
        );
        result.singular |= self.is_singular() || rhs.is_singular();
        result
    }

    fn mul_linear(self, rhs: [[f32; 2]; 2]) -> [[f32; 2]; 2] {
        let [[a, b], [c, d]] = rhs.map(|row| row.map(f64::from));
        self.linear.map(|row| {
            let [i, j] = row.map(f64::from);
            [(i * a + j * c) as f32, (i * b + j * d) as f32]
        })
    }

    pub fn transform_point(self, point: [f32; 2]) -> [f32; 2] {
        let [x, y] = point.map(f64::from);
        std::array::from_fn(|i| {
            let [a, b] = self.linear[i].map(f64::from);
            (a * x + b * y + f64::from(self.translation[i])) as f32
        })
    }

    pub fn inverse_transform_point(self, point: [f32; 2]) -> Option<[f32; 2]> {
        if self.is_singular() {
            return None;
        }
        let [[a, b], [c, d]] = self.linear.map(|row| row.map(f64::from));
        let det = a * d - b * c;
        let x = f64::from(point[0]) - f64::from(self.translation[0]);
        let y = f64::from(point[1]) - f64::from(self.translation[1]);
        let local = [
            ((d * x - b * y) / det) as f32,
            ((a * y - c * x) / det) as f32,
        ];
        local.iter().all(|v| v.is_finite()).then_some(local)
    }

    /// Recover a TRS if representable. Reflections use a negative Y scale;
    /// a sheared affine map must stay a matrix rather than silently losing shear.
    pub fn decompose(self) -> Option<Transform2d> {
        let [[a, b], [c, d]] = self.linear.map(|row| row.map(f64::from));
        let x = a.hypot(c);
        let y = b.hypot(d);
        if !(x as f32).is_finite()
            || !(y as f32).is_finite()
            || !self.translation.iter().all(|v| v.is_finite())
            || (a * b + c * d).abs() > 1e-6 * x * y
        {
            return None;
        }
        let angle = if x > 0. {
            c.atan2(a)
        } else if y > 0. {
            (-b).atan2(d)
        } else {
            0.
        };
        Some(Transform2d {
            translation: self.translation,
            rotation: angle as f32,
            scale: [x as f32, (if a * d < b * c { -y } else { y }) as f32],
        })
    }
}
