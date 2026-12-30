//! GPU-independent format, bounds and shader contracts. Pixel coordinates are
//! integers from the top left. A pass always stores its color attachment.
#![forbid(unsafe_code)]

use crate::{Error, FORMATS, Format, Layout, Payload, Shader, Stage};
/// Pipeline authors can describe the independent ABI through this bridge.
pub use pipit_pshd as pshd;

mod custom;
pub use custom::{CustomDrawPass, DrawBinding, DrawStream, IndexFormat, IndexStream};
mod descriptors;
pub use descriptors::*;

#[cfg(any(feature = "gpu", test))]
pub(crate) mod queue;
#[cfg(any(feature = "gpu", test))]
pub use queue::GraphicsStats;
#[cfg(any(feature = "gpu", test))]
pub(crate) mod state;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(feature = "gpu")]
pub use crate::native::graphics::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum PresentOutcome {
    Idle,
    Presented,
    SwapchainUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoadOp {
    Clear([f32; 4]),
    Load,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Blend {
    Opaque = 0,
    Premultiplied = 1,
    Straight = 2,
    Add = 3,
    Subtract = 4,
    Multiply = 5,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TextureKind {
    /// RGBA8, both color target and sampled texture.
    Color,
    Rgba8,
    R8,
    /// RGBA8 for `ReadTexture`, not interchangeable with a sampled texture.
    Storage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum BufferKind {
    Vertex,
    Index32,
    Storage,
    Index16,
}

/// Tightly packed vertex attributes, in location order, one per-vertex stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Attribute {
    Float2,
    Float3,
    Float4,
    Unorm8x4,
    Uint32,
}

impl Attribute {
    pub fn stride(attributes: &[Self]) -> Result<u32, Error> {
        if attributes.len() > 16 {
            return Err(Error::Graphics("too many vertex attributes"));
        }
        Ok(attributes
            .iter()
            .map(|a| match a {
                Self::Float2 => 8,
                Self::Float3 => 12,
                Self::Float4 => 16,
                Self::Unorm8x4 | Self::Uint32 => 4,
            })
            .sum())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub type Viewport = Rect;
pub type Scissor = Rect;

impl Rect {
    pub const fn full([width, height]: [u32; 2]) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    /// Also bounds exact integer to float conversion and signed scissor fields.
    pub fn validate(self, [w, h]: [u32; 2]) -> Result<(), Error> {
        if w.max(h) > 16384
            || self.width == 0
            || self.height == 0
            || self.x.checked_add(self.width).is_none_or(|n| n > w)
            || self.y.checked_add(self.height).is_none_or(|n| n > h)
        {
            return Err(Error::Graphics("empty or out-of-bounds rectangle"));
        }
        Ok(())
    }

    pub fn bytes(self, size: [u32; 2], kind: TextureKind) -> Result<u32, Error> {
        self.validate(size)?;
        Ok(self.width * self.height * if kind == TextureKind::R8 { 1 } else { 4 })
    }
}

/// Independent stage contract. Do not infer `layout` from the package.
pub struct StageSpec<'a> {
    pub shader: &'a Shader<'a>,
    pub entry: &'a str,
    pub layout: &'a Layout,
}

impl<'a> StageSpec<'a> {
    fn select(&self, stage: Stage, formats: &[Format]) -> Result<Payload<'a>, Error> {
        if self.layout.stage() != stage {
            return Err(Error::Shader("incorrect graphics stage"));
        }
        self.shader
            .select(self.entry, self.layout, formats)
            .map_err(Error::Shader)
    }
}

pub struct Program<'a> {
    pub vertex: StageSpec<'a>,
    pub fragment: StageSpec<'a>,
}

impl<'a> Program<'a> {
    /// Require one common backend and both logical entry points.
    pub fn select(&self, formats: &[Format]) -> Result<[Payload<'a>; 2], Error> {
        self.vertex.select(Stage::Vertex, &FORMATS)?;
        self.fragment.select(Stage::Fragment, &FORMATS)?;
        for f in formats {
            let one = std::slice::from_ref(f);
            if let (Ok(v), Ok(p)) = (
                self.vertex.select(Stage::Vertex, one),
                self.fragment.select(Stage::Fragment, one),
            ) {
                return Ok([v, p]);
            }
        }
        Err(Error::Shader("no common graphics shader format"))
    }
}
