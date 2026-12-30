use super::{Attribute, Blend, Error, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressMode {
    ClampToEdge,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TextureFormat {
    R8Unorm,
    Rgba8Unorm,
    Rgba8UnormSrgb,
    Bc7Unorm,
    Bc7UnormSrgb,
    Astc4x4Unorm,
    Astc4x4UnormSrgb,
    Depth32Float,
}

impl TextureFormat {
    pub(crate) fn supports_storage(self) -> bool {
        matches!(self, Self::R8Unorm | Self::Rgba8Unorm)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum SampleCount {
    One = 1,
    Four = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TextureUsage {
    Sampled,
    /// Also sampleable at one sample per pixel.
    Color,
    Depth,
    /// Readable by graphics and compute, writable by a separate compute pass.
    Storage,
    /// Single-sample RGBA color page. Generate the complete pyramid after each upload.
    Mipmapped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct TextureDesc {
    pub size: [u32; 2],
    pub format: TextureFormat,
    pub usage: TextureUsage,
    pub samples: SampleCount,
}

impl TextureDesc {
    pub fn validate(self) -> Result<(), Error> {
        use TextureFormat::*;
        Rect::full(self.size).validate(self.size)?;
        let valid = match self.usage {
            TextureUsage::Depth => self.format == Depth32Float,
            TextureUsage::Color => matches!(self.format, R8Unorm | Rgba8Unorm | Rgba8UnormSrgb),
            TextureUsage::Sampled => {
                self.format != Depth32Float && self.samples == SampleCount::One
            }
            TextureUsage::Mipmapped => {
                matches!(self.format, Rgba8Unorm | Rgba8UnormSrgb)
                    && self.samples == SampleCount::One
                    && self.size != [1, 1]
            }
            TextureUsage::Storage => {
                self.format.supports_storage() && self.samples == SampleCount::One
            }
        };
        valid.then_some(()).ok_or(Error::Graphics(
            "invalid texture format, usage or sample count",
        ))
    }

    /// Size of a tightly packed whole-image transfer. Compressed edge blocks
    /// still occupy 16 bytes; multisample images must be resolved first.
    pub fn transfer_bytes(self) -> Result<u32, Error> {
        self.validate()?;
        if self.samples != SampleCount::One || self.usage == TextureUsage::Depth {
            return Err(Error::Graphics("not a transferable color image"));
        }
        let [w, h] = self.size;
        Ok(match self.format {
            TextureFormat::R8Unorm => w * h,
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => w * h * 4,
            _ => w.div_ceil(4) * h.div_ceil(4) * 16,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DepthLoad {
    Clear(f32),
    Load,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthTest {
    Disabled,
    GreaterEqual { depth_write: bool },
}

/// Triangle lists. Locations run through the vertex attributes first, then
/// the per-instance attributes. Either tightly packed stream may be empty.
#[derive(Clone, Copy, Debug)]
pub struct PipelineDesc<'a> {
    pub vertex: &'a [Attribute],
    pub instance: &'a [Attribute],
    pub blend: Blend,
    pub color: TextureFormat,
    pub samples: SampleCount,
    pub depth: DepthTest,
}

impl Default for PipelineDesc<'_> {
    fn default() -> Self {
        Self {
            vertex: &[],
            instance: &[],
            blend: Blend::Opaque,
            color: TextureFormat::Rgba8Unorm,
            samples: SampleCount::One,
            depth: DepthTest::Disabled,
        }
    }
}

/// Single-use download slot. Mapping is possible only after a committed fence.
#[cfg(feature = "gpu")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadbackId(pub(crate) u32);
