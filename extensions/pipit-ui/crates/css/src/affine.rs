//! Pure-Rust 2D affine transform matrix (`[a, b, c, d, tx, ty]`) for layout, paint, and hit-testing.

use crate::{Dimension, Length, StyleContext, TransformOp};
use serde::{Deserialize, Serialize};

/// Column-major 2D affine matrix:
/// `x' = a * x + c * y + tx`
/// `y' = b * x + d * y + ty`
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Affine2D {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Affine2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2D {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub const fn to_array(self) -> [f32; 6] {
        [self.a, self.b, self.c, self.d, self.tx, self.ty]
    }

    pub const fn from_array(m: [f32; 6]) -> Self {
        Self {
            a: m[0],
            b: m[1],
            c: m[2],
            d: m[3],
            tx: m[4],
            ty: m[5],
        }
    }

    pub const fn translation(tx: f32, ty: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx,
            ty,
        }
    }

    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            tx: 0.0,
            ty: 0.0,
        }
    }

    pub fn rotation_deg(deg: f32) -> Self {
        let rad = deg.to_radians();
        let (sin, cos) = rad.sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    pub fn concat(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            tx: self.a * rhs.tx + self.c * rhs.ty + self.tx,
            ty: self.b * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    pub fn transform_point(self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.tx,
            self.b * x + self.d * y + self.ty,
        )
    }

    pub fn try_inverse(self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-8 || !det.is_finite() {
            return None;
        }
        let inv = 1.0 / det;
        let a = self.d * inv;
        let b = -self.b * inv;
        let c = -self.c * inv;
        let d = self.a * inv;
        let tx = -(a * self.tx + c * self.ty);
        let ty = -(b * self.tx + d * self.ty);
        Some(Self { a, b, c, d, tx, ty })
    }

    pub fn is_identity(self) -> bool {
        (self.a - 1.0).abs() < 1e-4
            && self.b.abs() < 1e-4
            && self.c.abs() < 1e-4
            && (self.d - 1.0).abs() < 1e-4
            && self.tx.abs() < 1e-4
            && self.ty.abs() < 1e-4
    }

    pub fn is_axis_aligned(self) -> bool {
        self.b.abs() < 1e-4 && self.c.abs() < 1e-4
    }
}

impl crate::ComputedStyle {
    /// Resolve `transform-origin` into local offsets `(ox, oy)` inside an element of `(width, height)`.
    pub fn resolve_transform_origin(
        &self,
        width: f32,
        height: f32,
        ctx: &crate::StyleContext,
    ) -> (f32, f32) {
        let ox = ctx
            .resolve_dimension_px(&self.transform_origin[0], width)
            .unwrap_or(width * 0.5);
        let oy = ctx
            .resolve_dimension_px(&self.transform_origin[1], height)
            .unwrap_or(height * 0.5);
        (ox, oy)
    }

    /// Resolve `transform_ops` into a [`ComputedTransform`](crate::ComputedTransform) using laid-out `(width, height)`.
    pub fn resolve_computed_transform(
        &self,
        width: f32,
        height: f32,
        ctx: &crate::StyleContext,
    ) -> crate::ComputedTransform {
        let (ox, oy) = self.resolve_transform_origin(width, height, ctx);
        let mut tf = crate::ComputedTransform {
            origin_x: if width.abs() > 1e-4 { ox / width } else { 0.5 },
            origin_y: if height.abs() > 1e-4 {
                oy / height
            } else {
                0.5
            },
            ..crate::ComputedTransform::default()
        };
        for op in &self.transform_ops {
            match op {
                crate::TransformOp::Translate(x, y) => {
                    tf.translate_x += ctx.resolve_dimension_px(x, width).unwrap_or(0.0);
                    tf.translate_y += ctx.resolve_dimension_px(y, height).unwrap_or(0.0);
                }
                crate::TransformOp::TranslateX(x) => {
                    tf.translate_x += ctx.resolve_dimension_px(x, width).unwrap_or(0.0);
                }
                crate::TransformOp::TranslateY(y) => {
                    tf.translate_y += ctx.resolve_dimension_px(y, height).unwrap_or(0.0);
                }
                crate::TransformOp::Scale(sx, sy) => {
                    tf.scale_x *= *sx;
                    tf.scale_y *= *sy;
                }
                crate::TransformOp::ScaleX(sx) => tf.scale_x *= *sx,
                crate::TransformOp::ScaleY(sy) => tf.scale_y *= *sy,
                crate::TransformOp::RotateDeg(deg) => tf.rotate_deg += *deg,
            }
        }
        tf
    }

    /// Resolve the element's 2D affine transform around its laid-out box in logical viewport space,
    /// preserving the exact CSS `transform` operation order and `%`/`px` `transform-origin`.
    pub fn resolve_transform_affine(
        &self,
        rect_x: f32,
        rect_y: f32,
        width: f32,
        height: f32,
        ctx: &crate::StyleContext,
    ) -> Affine2D {
        let (local_ox, local_oy) = self.resolve_transform_origin(width, height, ctx);
        let ox = rect_x + local_ox;
        let oy = rect_y + local_oy;
        if self.transform_animated {
            if self.transform.is_identity() {
                return Affine2D::IDENTITY;
            }
            return Affine2D::translation(
                ox + self.transform.translate_x,
                oy + self.transform.translate_y,
            )
            .concat(Affine2D::rotation_deg(self.transform.rotate_deg))
            .concat(Affine2D::scale(
                self.transform.scale_x,
                self.transform.scale_y,
            ))
            .concat(Affine2D::translation(-ox, -oy));
        }
        if self.transform_ops.is_empty() {
            return Affine2D::IDENTITY;
        }
        let mut m = Affine2D::translation(ox, oy);
        for op in &self.transform_ops {
            let step = match op {
                crate::TransformOp::Translate(x, y) => Affine2D::translation(
                    ctx.resolve_dimension_px(x, width).unwrap_or(0.0),
                    ctx.resolve_dimension_px(y, height).unwrap_or(0.0),
                ),
                crate::TransformOp::TranslateX(x) => {
                    Affine2D::translation(ctx.resolve_dimension_px(x, width).unwrap_or(0.0), 0.0)
                }
                crate::TransformOp::TranslateY(y) => {
                    Affine2D::translation(0.0, ctx.resolve_dimension_px(y, height).unwrap_or(0.0))
                }
                crate::TransformOp::Scale(sx, sy) => Affine2D::scale(*sx, *sy),
                crate::TransformOp::ScaleX(sx) => Affine2D::scale(*sx, 1.0),
                crate::TransformOp::ScaleY(sy) => Affine2D::scale(1.0, *sy),
                crate::TransformOp::RotateDeg(deg) => Affine2D::rotation_deg(*deg),
            };
            m = m.concat(step);
        }
        m.concat(Affine2D::translation(-ox, -oy))
    }
}

/// Resolve percentage/viewport lengths inside `transform_ops` into pixel-only [`TransformOp`]s
/// against the element's laid-out `(width, height)`, preserving exact operation order.
pub fn resolve_transform_ops_px(
    ops: &[TransformOp],
    width: f32,
    height: f32,
    ctx: &StyleContext,
) -> Vec<TransformOp> {
    ops.iter()
        .map(|op| match op {
            TransformOp::Translate(x, y) => TransformOp::Translate(
                Dimension::Length(Length::px(
                    ctx.resolve_dimension_px(x, width).unwrap_or(0.0),
                )),
                Dimension::Length(Length::px(
                    ctx.resolve_dimension_px(y, height).unwrap_or(0.0),
                )),
            ),
            TransformOp::TranslateX(x) => TransformOp::TranslateX(Dimension::Length(Length::px(
                ctx.resolve_dimension_px(x, width).unwrap_or(0.0),
            ))),
            TransformOp::TranslateY(y) => TransformOp::TranslateY(Dimension::Length(Length::px(
                ctx.resolve_dimension_px(y, height).unwrap_or(0.0),
            ))),
            TransformOp::Scale(sx, sy) => TransformOp::Scale(*sx, *sy),
            TransformOp::ScaleX(sx) => TransformOp::ScaleX(*sx),
            TransformOp::ScaleY(sy) => TransformOp::ScaleY(*sy),
            TransformOp::RotateDeg(deg) => TransformOp::RotateDeg(*deg),
        })
        .collect()
}

fn identity_op_like(op: &TransformOp) -> TransformOp {
    match op {
        TransformOp::Translate(..) => TransformOp::Translate(
            Dimension::Length(Length::ZERO),
            Dimension::Length(Length::ZERO),
        ),
        TransformOp::TranslateX(_) => TransformOp::TranslateX(Dimension::Length(Length::ZERO)),
        TransformOp::TranslateY(_) => TransformOp::TranslateY(Dimension::Length(Length::ZERO)),
        TransformOp::Scale(..) => TransformOp::Scale(1.0, 1.0),
        TransformOp::ScaleX(_) => TransformOp::ScaleX(1.0),
        TransformOp::ScaleY(_) => TransformOp::ScaleY(1.0),
        TransformOp::RotateDeg(_) => TransformOp::RotateDeg(0.0),
    }
}

fn px_val(dim: &Dimension) -> Option<f32> {
    match dim {
        Dimension::Length(l) => Some(l.value),
        _ => None,
    }
}

fn lerp_op(a: &TransformOp, b: &TransformOp, t: f32) -> Option<TransformOp> {
    let lerp = crate::computed::interpolate_f32;
    match (a, b) {
        (TransformOp::Translate(ax, ay), TransformOp::Translate(bx, by)) => {
            Some(TransformOp::Translate(
                Dimension::Length(Length::px(lerp(px_val(ax)?, px_val(bx)?, t))),
                Dimension::Length(Length::px(lerp(px_val(ay)?, px_val(by)?, t))),
            ))
        }
        (TransformOp::TranslateX(ax), TransformOp::TranslateX(bx)) => {
            Some(TransformOp::TranslateX(Dimension::Length(Length::px(
                lerp(px_val(ax)?, px_val(bx)?, t),
            ))))
        }
        (TransformOp::TranslateY(ay), TransformOp::TranslateY(by)) => {
            Some(TransformOp::TranslateY(Dimension::Length(Length::px(
                lerp(px_val(ay)?, px_val(by)?, t),
            ))))
        }
        (TransformOp::Scale(asx, asy), TransformOp::Scale(bsx, bsy)) => {
            Some(TransformOp::Scale(lerp(*asx, *bsx, t), lerp(*asy, *bsy, t)))
        }
        (TransformOp::ScaleX(asx), TransformOp::ScaleX(bsx)) => {
            Some(TransformOp::ScaleX(lerp(*asx, *bsx, t)))
        }
        (TransformOp::ScaleY(asy), TransformOp::ScaleY(bsy)) => {
            Some(TransformOp::ScaleY(lerp(*asy, *bsy, t)))
        }
        (TransformOp::RotateDeg(ad), TransformOp::RotateDeg(bd)) => {
            Some(TransformOp::RotateDeg(lerp(*ad, *bd, t)))
        }
        _ => None,
    }
}

/// Pairwise-interpolate two pixel-resolved transform lists when their operation kinds match
/// (or one side is `none`/empty), preserving CSS transform order. Returns `None` to fall back
/// to matrix decomposition when the operation lists are structurally incompatible.
pub fn interpolate_resolved_transform_ops(
    a: &[TransformOp],
    b: &[TransformOp],
    t: f32,
) -> Option<Vec<TransformOp>> {
    if a.is_empty() && b.is_empty() {
        return Some(Vec::new());
    }
    if a.is_empty() {
        return b
            .iter()
            .map(|op| lerp_op(&identity_op_like(op), op, t))
            .collect();
    }
    if b.is_empty() {
        return a
            .iter()
            .map(|op| lerp_op(op, &identity_op_like(op), t))
            .collect();
    }
    if a.len() != b.len() {
        return None;
    }
    a.iter().zip(b).map(|(oa, ob)| lerp_op(oa, ob, t)).collect()
}
