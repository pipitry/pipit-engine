//! The offline compiler accepts densely packed float4 lanes only. Integer
//! words occupy the same four bytes and are read with `asuint`, never cast.
use bytemuck::{Pod, Zeroable};
use std::mem::{align_of, offset_of, size_of};

/// Storage-buffer element for one six-vertex quad. A zero flags word selects
/// a straight-alpha RGBA texture. Targets carry their own sampling mode.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct QuadInstance {
    /// World position of the anchor.
    pub position: [f32; 2],
    pub size: [f32; 2],
    /// Normalized relative to the top left, before rotation.
    pub anchor: [f32; 2],
    /// Counterclockwise radians in world space.
    pub rotation: f32,
    /// World units, clamped to half the smaller dimension by the shader.
    pub radius: f32,
    /// Left, top, right, bottom. Reversed endpoints mirror the texture.
    pub uv: [f32; 4],
    /// Linear, premultiplied RGBA tint.
    pub color: [f32; 4],
    /// Host texture-table key. One sampled texture is bound per draw.
    pub texture_slot: u32,
    pub flags: u32,
    pub reserved: [u32; 2],
}

impl Default for QuadInstance {
    fn default() -> Self {
        Self {
            size: [1.; 2],
            anchor: [0.5; 2],
            uv: [0., 0., 1., 1.],
            color: [1.; 4],
            ..Self::zeroed()
        }
    }
}

impl QuadInstance {
    /// Texture RGB already includes texture alpha.
    pub const PREMULTIPLIED: u32 = 1;
    /// Red channel is coverage, e.g. an R8 glyph atlas.
    pub const MASK_RED: u32 = 2;
    /// Ignore the sampled color. The pipeline still requires a valid texture.
    pub const SOLID: u32 = 4;

    pub fn with_tint(mut self, [r, g, b, a]: [f32; 4]) -> Self {
        self.color = [r * a, g * a, b * a, a];
        self
    }

    pub(super) fn valid(&self) -> bool {
        self.position
            .into_iter()
            .chain(self.anchor)
            .chain(self.uv)
            .all(f32::is_finite)
            && self.size.into_iter().all(|v| v.is_finite() && v > 0.)
            && self.rotation.is_finite()
            && self.radius.is_finite()
            && self.radius >= 0.
            && (0.0..=1.0).contains(&self.color[3])
            && self.color[..3]
                .iter()
                .all(|v| (0.0..=self.color[3]).contains(v))
            && matches!(
                self.flags,
                0 | Self::PREMULTIPLIED | Self::MASK_RED | Self::SOLID
            )
            && self.reserved == [0; 2]
    }
}

/// Vertex uniform. The matrix occupies four consecutive columns. Draws
/// always start at vertex and instance ID zero on the backend.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct QuadUniform {
    pub projection: [[f32; 4]; 4],
    pub first_instance: u32,
    /// Rounded-edge smoothing width in world units (one physical pixel).
    pub edge_width: f32,
    /// CameraKey::quad_mode(source) and the straight-alpha output flag.
    pub reserved: [u32; 2],
}

/// One-to-one presentation; zeroed means a linear copy without grading.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct PresentUniform {
    pub grayscale: f32,
    pub brightness: f32,
    pub vignette: f32,
    pub encode_srgb: f32,
}

macro_rules! assert_layout {
    ($ty:ty, $bytes:literal, $($field:ident: $offset:literal),+ $(,)?) => {
        const _: () = {
            assert!(size_of::<$ty>() == $bytes);
            assert!(align_of::<$ty>() == 16);
            $(assert!(offset_of!($ty, $field) == $offset);)+
        };
    };
}

assert_layout!(QuadInstance, 80,
    position: 0, size: 8,
    anchor: 16, rotation: 24, radius: 28,
    uv: 32, color: 48,
    texture_slot: 64, flags: 68, reserved: 72,
);
assert_layout!(QuadUniform, 80,
    projection: 0, first_instance: 64, edge_width: 68, reserved: 72,
);
assert_layout!(PresentUniform, 16,
    grayscale: 0, brightness: 4, vignette: 8, encode_srgb: 12,
);
