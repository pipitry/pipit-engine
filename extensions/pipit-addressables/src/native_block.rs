//! PTEX v1: straight-alpha, tightly packed levels, largest first. The fixed
//! header is a *footer* so an owned pack entry becomes a GPU upload by
//! truncation alone (no allocation, memmove, or offset in the renderer).
#![forbid(unsafe_code)]
use crate::{
    config::MAX_IMAGE_SIZE,
    pack::{MAX_ASSET_SIZE, invalid},
};
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Format {
    Bc7Srgb = 1,
    Bc7Unorm = 2,
    Astc4x4Srgb = 3,
    Astc4x4Unorm = 4,
    Rgba8Srgb = 5,
    Rgba8Unorm = 6,
}

impl Format {
    pub const fn block_dimensions(self) -> (u32, u32) {
        match self {
            Self::Rgba8Srgb | Self::Rgba8Unorm => (1, 1),
            _ => (4, 4),
        }
    }

    /// Bytes per tightly packed row of blocks (pixels for RGBA8).
    pub fn row_stride(self, width: u32) -> Option<usize> {
        let (x, _) = self.block_dimensions();
        let blocks = usize::try_from(width.div_ceil(x)).ok()?;
        blocks.checked_mul(if x == 1 { 4 } else { 16 })
    }

    pub fn byte_size(self, width: u32, height: u32) -> Option<usize> {
        let (_, y) = self.block_dimensions();
        let rows = usize::try_from(height.div_ceil(y)).ok()?;
        self.row_stride(width)?.checked_mul(rows)
    }
}

/// Optional device capabilities. Both RGBA8 variants are baseline formats.
#[derive(Default, Debug, Copy, Clone)]
pub struct SupportedFormats {
    pub bc7_srgb: bool,
    pub bc7_unorm: bool,
    pub astc4x4_srgb: bool,
    pub astc4x4_unorm: bool,
}

impl SupportedFormats {
    /// UI picture shaders read encoded color; effects and scene textures use
    /// the authored transfer function. Never substitute a different codec.
    pub fn check(self, format: Format, hardware_decode: bool) -> io::Result<()> {
        use Format::*;
        let ok = match format {
            Bc7Srgb if hardware_decode => self.bc7_srgb,
            Bc7Srgb | Bc7Unorm => self.bc7_unorm,
            Astc4x4Srgb if hardware_decode => self.astc4x4_srgb,
            Astc4x4Srgb | Astc4x4Unorm => self.astc4x4_unorm,
            Rgba8Srgb | Rgba8Unorm => true,
        };
        if !ok {
            return Err(invalid(format!(
                "unsupported PTEX {format:?} (hardware decode: {hardware_decode}); repack for this device"
            )));
        }
        Ok(())
    }
}

pub mod cpu;

const HEADER: usize = 20;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    pub mip_count: u8,
}

impl Header {
    fn validate(self, length: usize) -> io::Result<()> {
        let side = self.width.max(self.height);
        if self.width == 0
            || self.height == 0
            || side > MAX_IMAGE_SIZE
            || self.mip_count == 0
            || u32::from(self.mip_count) > side.ilog2() + 1
            || length as u64 > MAX_ASSET_SIZE - HEADER as u64
        {
            return Err(invalid("invalid PTEX dimensions, mip count or length"));
        }
        let mut remaining = length;
        for level in 0..self.mip_count {
            remaining = self
                .format
                .byte_size((self.width >> level).max(1), (self.height >> level).max(1))
                .and_then(|size| remaining.checked_sub(size))
                .ok_or_else(|| invalid("short PTEX level"))?;
        }
        if remaining != 0 {
            return Err(invalid("trailing PTEX data"));
        }
        Ok(())
    }

    /// LE: magic, version, format, mip count, straight-alpha marker, w, h,
    /// CRC32 over payload and metadata (including the transfer function).
    pub fn wrap(self, mut data: Vec<u8>) -> io::Result<Vec<u8>> {
        self.validate(data.len())?;
        data.extend_from_slice(b"PTEX");
        data.extend([1, self.format as u8, self.mip_count, 1]);
        data.extend(self.width.to_le_bytes());
        data.extend(self.height.to_le_bytes());
        data.extend(crc32fast::hash(&data).to_le_bytes());
        Ok(data)
    }

    pub fn parse(data: &[u8]) -> io::Result<Self> {
        use Format::*;
        let (body, h) = data.split_at(data.len().saturating_sub(HEADER));
        if h.len() != HEADER || &h[..5] != b"PTEX\x01" || h[7] != 1 {
            return Err(invalid("invalid PTEX signature, version or alpha"));
        }
        let word = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
        let format = match h[5] {
            1 => Bc7Srgb,
            2 => Bc7Unorm,
            3 => Astc4x4Srgb,
            4 => Astc4x4Unorm,
            5 => Rgba8Srgb,
            6 => Rgba8Unorm,
            _ => return Err(invalid("unknown PTEX format")),
        };
        let header = Self {
            width: word(8),
            height: word(12),
            format,
            mip_count: h[6],
        };
        header.validate(body.len())?;
        if crc32fast::hash(&data[..data.len() - 4]) != word(16) {
            return Err(invalid("invalid PTEX checksum"));
        }
        Ok(header)
    }

    /// Current GPU registries accept a single base level, never a concatenated chain.
    pub fn take(data: &mut Vec<u8>) -> io::Result<Self> {
        let header = Self::parse(data)?;
        if header.mip_count != 1 {
            return Err(invalid("expected one PTEX level"));
        }
        data.truncate(data.len() - HEADER);
        Ok(header)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_layout_and_zero_copy() {
        use Format::*;
        for format in [
            Bc7Srgb,
            Bc7Unorm,
            Astc4x4Srgb,
            Astc4x4Unorm,
            Rgba8Srgb,
            Rgba8Unorm,
        ] {
            let h = Header {
                width: 7,
                height: 5,
                format,
                mip_count: 1,
            };
            let (base, tail) = if format.block_dimensions().0 == 4 {
                (64, 32)
            } else {
                (140, 28)
            };
            let mut bytes = h.wrap(vec![37; base]).unwrap();
            for i in 0..bytes.len() {
                bytes[i] ^= 1;
                assert!(Header::parse(&bytes).is_err());
                bytes[i] ^= 1;
                assert!(Header::parse(&bytes[..i]).is_err());
            }
            let ptr = bytes.as_ptr();
            assert_eq!(Header::take(&mut bytes).unwrap(), h);
            assert_eq!(bytes.as_ptr(), ptr);
            assert_eq!(bytes.len(), base);
            let chain = Header { mip_count: 3, ..h };
            let mut data = chain.wrap(vec![0; base + tail]).unwrap();
            assert_eq!(Header::parse(&data).unwrap(), chain);
            assert!(Header::take(&mut data).is_err());
            for n in [base + tail - 1, base + tail + 1] {
                assert!(chain.wrap(vec![0; n]).is_err());
            }
            for bad in [
                Header { width: 0, ..h },
                Header { height: 16385, ..h },
                Header { mip_count: 0, ..h },
                Header { mip_count: 4, ..h },
            ] {
                assert!(bad.validate(base).is_err());
            }
        }
    }
}
