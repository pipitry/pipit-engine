use super::{GlyphKey, Rasterizer, atlas::Resident};
use crate::{Surface, UiInstance, css::Affine2D};

/// Resolve once per run, after composing all transforms (including the world
/// camera). Physical target rounding/stretch can differ from nominal DPI.
pub(crate) fn physical_em(em: f32, tf: Affine2D, surface: Surface) -> u16 {
    let [sx, sy] = surface.scale();
    let x = (tf.a * sx).hypot(tf.b * sy);
    let y = (tf.c * sx).hypot(tf.d * sy);
    let requested = (em * x.max(y)).clamp(1., 384.);
    // Preserve small hinted steps; limit large animated titles to a bounded
    // set of buckets. Never use the clamped size for logical layout.
    let step = if requested <= 64. {
        1.
    } else if requested <= 128. {
        2.
    } else {
        4.
    };
    ((requested / step).round() * step) as u16
}

#[derive(Clone, Copy)]
pub(crate) struct GlyphPaint {
    pub key: GlyphKey,
    em: f32,
    ascent: f32,
}

impl GlyphPaint {
    pub fn new(mut key: GlyphKey, face: &impl Rasterizer, em: f32, px: u16) -> Self {
        if face.supports_sizes() {
            key.px = px;
        }
        Self {
            key,
            em,
            ascent: face.ascent_em() * em,
        }
    }

    /// Convert the pen cell to the padded ink quad. Never feed hinted widths
    /// back into the pen: that would accumulate rounding and move line breaks.
    pub fn place(self, q: &mut UiInstance, glyph: Resident, surface: Surface) {
        if self.key.px == 0 {
            return;
        }
        let [x, y, ..] = q.rect;
        let [left, top] = glyph.bearing;
        let unit = self.em / f32::from(self.key.px);
        let [a, b, c, d] = q.linear;
        let [sx, sy] = surface.scale();
        let [tx, ty] = q.translation;
        let aligned = b == 0. && c == 0.;
        let axis = |pen: f32, offset: f32, len: u32, scale: f32, shift: f32| {
            let length = len as f32 * unit;
            if !aligned || scale == 0. {
                return (pen + offset * unit, length);
            }
            // Snap the baseline (including translation), then the independent
            // bearing and extent. Reflections keep a positive local extent.
            let origin = (pen * scale + shift).round();
            let start = origin + (offset * unit * scale).round();
            (
                (start - shift) / scale,
                (length * scale.abs()).round().max(1.) / scale.abs(),
            )
        };
        let (x, w) = axis(x, left as f32 - 1., glyph.rect.width, a * sx, tx * sx);
        let (y, h) = axis(
            y + self.ascent,
            -(top as f32) - 1.,
            glyph.rect.height,
            d * sy,
            ty * sy,
        );
        q.rect = [x, y, w, h];
    }
}
