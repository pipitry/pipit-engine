use super::GlyphKey;
use crate::{
    Bounds,
    css::{Affine2D, CssColor, TextAlign, WhiteSpace, WordBreak},
    dom::TextMeasureResult,
};

/// All dimensions are logical pixels. None for max_width means unconstrained.
#[derive(Clone, Copy, Debug)]
pub struct TextStyle<'a> {
    pub family: &'a str,
    pub weight: u16,
    pub size: f32,
    pub line_height: Option<f32>,
    pub spacing: f32,
    pub white_space: WhiteSpace,
    pub word_break: WordBreak,
    pub align: TextAlign,
    pub max_width: Option<f32>,
}

impl Default for TextStyle<'_> {
    fn default() -> Self {
        Self {
            family: "",
            weight: 400,
            size: 16.,
            line_height: None,
            spacing: 0.,
            white_space: WhiteSpace::Normal,
            word_break: WordBreak::Normal,
            align: TextAlign::Left,
            max_width: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub key: GlyphKey,
    pub bounds: Bounds,
}

impl PositionedGlyph {
    // Check the original cell, not the positive area added by shadow blur.
    pub(crate) fn drawable(&self) -> bool {
        let [_, _, w, h] = self.bounds.0;
        w > 0. && h > 0. && self.bounds.0.into_iter().all(f32::is_finite)
    }
}

/// Fill via `UiEmitter::layout_world`, without a DOM. Only logical positions
/// are cached; `emit_world` resolves every UV against the current pinned set.
#[derive(Default)]
pub struct WorldTextLayout {
    pub(crate) stamp: Option<(u64, f32)>,
    pub(crate) size: TextMeasureResult,
    pub(crate) em: f32,
    pub(crate) cells: Vec<PositionedGlyph>,
}

impl WorldTextLayout {
    pub fn size(&self) -> TextMeasureResult {
        self.size
    }
    pub fn glyphs(&self) -> &[PositionedGlyph] {
        &self.cells
    }
}

/// Transform maps layout-local pixels to the logical viewport. Supply a
/// camera-composed transform to place a label in world space.
pub struct WorldText<'a> {
    pub layout: &'a WorldTextLayout,
    pub transform: Affine2D,
    pub color: CssColor,
}
