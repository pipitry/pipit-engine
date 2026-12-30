//! CPU text layout and a frame-pinned, multi-face R8 glyph cache.

mod atlas;
pub(crate) mod fonts;
mod layout;
mod placement;
pub(crate) use placement::{GlyphPaint, physical_em};
mod world;
#[cfg(feature = "ttf")]
pub use fonts::Ttf;
pub use fonts::{FaceId, FontBook, GlyphKey, Rasterizer};
pub use world::{PositionedGlyph, TextStyle, WorldText, WorldTextLayout};
#[cfg(feature = "ttf")]
mod ttf;

pub use atlas::{Bitmap, Frame, GlyphAtlas, Pins, Rect, Upload};
pub use layout::{GlyphPosition, Metrics, layout};
#[cfg(feature = "ttf")]
pub use ttf::{Font, Run, TextAtlas, TtfHost};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidSize,
    InvalidBitmap,
    Full,
    OutOfMemory,
    UnknownFace,
    StaleLayout,
    #[cfg(feature = "ttf")]
    MissingGlyph(char),
    #[cfg(feature = "ttf")]
    Native(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSize => f.write_str("invalid or excessive dimensions"),
            Self::InvalidBitmap => f.write_str("R8 length does not match dimensions"),
            Self::Full => f.write_str("no shelf fits without evicting visible glyphs"),
            Self::OutOfMemory => f.write_str("pixel buffer allocation failed"),
            Self::UnknownFace => f.write_str("unknown face in fallback chain"),
            Self::StaleLayout => f.write_str("world text belongs to another emitter or scale"),
            #[cfg(feature = "ttf")]
            Self::MissingGlyph(ch) => write!(f, "font has no glyph for {ch:?}"),
            #[cfg(feature = "ttf")]
            Self::Native(reason) => write!(f, "SDL3_ttf: {reason}"),
        }
    }
}

impl std::error::Error for Error {}
