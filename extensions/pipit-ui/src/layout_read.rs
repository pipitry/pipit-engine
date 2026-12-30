use crate::{
    Bounds,
    css::Affine2D,
    dom::{NodeId, TextMeasureResult},
    text::PositionedGlyph,
};
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct GlyphRead {
    pub cell: PositionedGlyph,
    pub line_index: usize,
    /// True only if a foreground instance survived clipping and atlas resolution.
    pub drawn: bool,
}
impl std::ops::Deref for GlyphRead {
    type Target = PositionedGlyph;
    fn deref(&self) -> &Self::Target {
        &self.cell
    }
}
impl From<PositionedGlyph> for GlyphRead {
    fn from(cell: PositionedGlyph) -> Self {
        Self {
            cell,
            line_index: 0,
            drawn: false,
        }
    }
}
/// Borrowed text-run geometry in logical pixels, including clipped cells but
/// excluding shadows. Transform maps cell bounds into surface space. Scale
/// is the value supplied to the font book, not a second layout multiplier.
#[derive(Clone, Copy, Debug)]
pub struct TextLayoutRead<'a> {
    pub glyphs: &'a [GlyphRead],
    pub size: TextMeasureResult,
    pub line_count: usize,
    pub transform: Affine2D,
    pub clip: Bounds,
    pub font_size: f32,
    pub raster_scale: f32,
}
impl<'a> TextLayoutRead<'a> {
    pub fn glyphs(&self) -> std::slice::Iter<'a, GlyphRead> {
        self.glyphs.iter()
    }
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }
}
pub(crate) struct Run {
    pub node: NodeId,
    pub range: Range<usize>,
    pub size: TextMeasureResult,
    pub line_count: usize,
    pub transform: Affine2D,
    pub clip: Bounds,
    pub font_size: f32,
    pub raster_scale: f32,
}
// Retain the actual positioning and emission buffers, not a copy of the DOM
// or per-run vectors. Clearing a frame keeps both high-water marks.
#[derive(Default)]
pub(crate) struct Layouts {
    pub glyphs: Vec<GlyphRead>,
    pub runs: Vec<Run>,
}
impl Layouts {
    pub fn clear(&mut self) {
        self.glyphs.clear();
        self.runs.clear();
    }
    pub fn read(&self, node: NodeId) -> Option<TextLayoutRead<'_>> {
        let r = self.runs.iter().find(|r| r.node == node)?;
        Some(TextLayoutRead {
            glyphs: self.glyphs.get(r.range.clone())?,
            size: r.size,
            line_count: r.line_count,
            transform: r.transform,
            clip: r.clip,
            font_size: r.font_size,
            raster_scale: r.raster_scale,
        })
    }
}
