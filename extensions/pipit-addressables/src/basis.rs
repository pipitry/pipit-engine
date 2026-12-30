//! Single-image, straight-alpha UASTC pages. No device access, gamma conversion
//! or premultiplication: the authoring transfer function selects the upload format.
#![forbid(unsafe_code)]

use crate::{
    config::MAX_IMAGE_SIZE,
    decoder::{AssetDecoder, DecodedAsset},
    pack::{MAX_ASSET_SIZE, invalid},
};
use basis_universal::{TranscodeParameters, Transcoder, TranscoderTextureFormat};
use std::io;

#[cfg(test)]
mod tests;

pub use crate::native_block::{Format as TranscodedFormat, SupportedFormats};
impl TranscodedFormat {
    fn codec(self) -> TranscoderTextureFormat {
        match self {
            Self::Bc7Srgb | Self::Bc7Unorm => TranscoderTextureFormat::BC7_RGBA,
            Self::Astc4x4Srgb | Self::Astc4x4Unorm => TranscoderTextureFormat::ASTC_4x4_RGBA,
            Self::Rgba8Srgb | Self::Rgba8Unorm => TranscoderTextureFormat::RGBA32,
        }
    }
}

impl SupportedFormats {
    pub fn select(self, srgb: bool) -> TranscodedFormat {
        use TranscodedFormat::*;
        match srgb {
            true if self.bc7_srgb => Bc7Srgb,
            true if self.astc4x4_srgb => Astc4x4Srgb,
            true => Rgba8Srgb,
            false if self.bc7_unorm => Bc7Unorm,
            false if self.astc4x4_unorm => Astc4x4Unorm,
            false => Rgba8Unorm,
        }
    }
}

/// Use e.g. a catalog path or `AssetId::key()` as the identity. The revision
/// distinguishes in-place edits that preserve that identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TranscodeKey<I> {
    pub asset: I,
    pub revision: u64,
    pub format: TranscodedFormat,
    pub mip: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TranscodedPage {
    /// Logical extent of the selected mip, not rounded up to block boundaries.
    pub width: u32,
    pub height: u32,
    pub mip: u32,
    pub levels: u32,
    pub format: TranscodedFormat,
    pub bytes: Vec<u8>,
}

/// Register as `"basis"` in a decoder registry scoped to one device and mip.
#[derive(Default, Debug, Clone, Copy)]
pub struct BasisDecoder {
    pub supported: SupportedFormats,
    pub mip: u32,
}

impl AssetDecoder<TranscodedPage> for BasisDecoder {
    fn decode(&self, bytes: &[u8]) -> io::Result<DecodedAsset<TranscodedPage>> {
        Ok(DecodedAsset {
            value: self.transcode(bytes)?,
            dependencies: Vec::new(),
        })
    }
}

impl BasisDecoder {
    pub fn transcode(self, bytes: &[u8]) -> io::Result<TranscodedPage> {
        let header = Header::validate(bytes)?;
        if self.mip >= header.levels {
            return Err(invalid("Basis mip out of range"));
        }
        let (width, height) = header.extent(self.mip);
        let format = self.supported.select(header.srgb);
        let size = format
            .byte_size(width, height)
            .filter(|&n| n as u64 <= MAX_ASSET_SIZE)
            .ok_or_else(|| invalid("Basis output too large"))?;

        let mut codec = Transcoder::new();
        if !codec.validate_file_checksums(bytes, true) {
            return Err(invalid("invalid Basis header or checksum"));
        }
        codec
            .prepare_transcoding(bytes)
            .map_err(|_| invalid("cannot prepare UASTC"))?;
        let params = TranscodeParameters {
            level_index: self.mip,
            ..Default::default()
        };
        let bytes = codec
            .transcode_image_level(bytes, format.codec(), params)
            .map_err(|err| invalid(format!("UASTC transcode: {err:?}")))?;
        if bytes.len() != size {
            return Err(invalid("wrong UASTC output length"));
        }
        Ok(TranscodedPage {
            width,
            height,
            mip: self.mip,
            levels: header.levels,
            format,
            bytes,
        })
    }
}

struct Header {
    width: u32,
    height: u32,
    levels: u32,
    srgb: bool,
}

// Packed LE basis_file_header and basis_slice_desc in basisu_file_headers.h.
// Check exact offsets and lengths *before* handing slices to C++: its CRC
// check trusts a 32-bit header_size + data_size, and the Rust binding sizes
// an output from the declared block count, not the actual compressed payload.
const HEADER: usize = 77;
const SLICE: usize = 23;
const SRGB: u16 = 16;
const ALPHA: u16 = 4;

fn word(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn offset(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize
}

impl Header {
    fn extent(&self, level: u32) -> (u32, u32) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    fn validate(data: &[u8]) -> io::Result<Self> {
        if data.len() < HEADER + SLICE
            || data.len() as u64 > MAX_ASSET_SIZE
            || &data[..2] != b"sB"
            || word(data, 2) != 0x13
            || word(data, 4) as usize != HEADER
            || offset(data, 8) != data.len() - HEADER
        {
            return Err(invalid("invalid Basis signature, version or length"));
        }
        let flags = word(data, 21);
        // One unflipped 2D UASTC image, no external tables or extensions.
        if data[17..20] != [1, 0, 0]
            || data[20] != 1
            || data[23] != 0
            || flags & !(SRGB | ALPHA) != 0
            || offset(data, 65) != HEADER
            || data[39..65] != [0; 26]
            || data[69..HEADER] != [0; 8]
        {
            return Err(invalid("expected a single 2D UASTC image"));
        }
        let header = Self {
            width: word(data, HEADER + 5).into(),
            height: word(data, HEADER + 7).into(),
            levels: u32::from_le_bytes([data[14], data[15], data[16], 0]),
            srgb: flags & SRGB != 0,
        };
        let side = header.width.max(header.height);
        if header.width == 0 || header.height == 0 || side > MAX_IMAGE_SIZE {
            return Err(invalid("invalid Basis dimensions"));
        }
        if !(1..=side.ilog2() + 1).contains(&header.levels) {
            return Err(invalid("invalid Basis mip count"));
        }
        header.validate_slices(data)?;
        Ok(header)
    }

    fn validate_slices(&self, data: &[u8]) -> io::Result<()> {
        // At most 15 descriptors after the side limit above.
        let mut next = HEADER + self.levels as usize * SLICE;
        let table = data
            .get(HEADER..next)
            .ok_or_else(|| invalid("short Basis slice table"))?;
        for (level, desc) in table.as_chunks::<SLICE>().0.iter().enumerate() {
            let (w, h) = self.extent(level as u32);
            let (x, y) = (w.div_ceil(4), h.div_ceil(4));
            let len = (x * y * 16) as usize; // each axis <= 4096 blocks
            if desc[..3] != [0; 3]
                || desc[3] as usize != level
                || desc[4] & !3 != 0
                || [5, 7, 9, 11].map(|i| u32::from(word(desc, i))) != [w, h, x, y]
                || offset(desc, 13) != next
                || offset(desc, 17) != len
                || len > data.len() - next
            {
                return Err(invalid("invalid UASTC mip layout"));
            }
            next += len;
        }
        if next != data.len() {
            return Err(invalid("trailing Basis data"));
        }
        Ok(())
    }
}
