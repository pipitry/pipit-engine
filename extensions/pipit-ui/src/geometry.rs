use crate::{
    css::Affine2D,
    dom::{CanvasSlotInfo, LayoutBox, Viewport},
};

/// Logical input and layout space, plus the actual target (possibly stretched).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    pub logical: Viewport,
    pub physical: [u32; 2],
}

impl From<Viewport> for Surface {
    fn from(logical: Viewport) -> Self {
        let physical =
            [logical.width, logical.height].map(|v| (v * logical.scale_factor).round() as u32);
        Self { logical, physical }
    }
}

impl Surface {
    pub fn scale(self) -> [f32; 2] {
        let v = self.logical;
        if v.width <= 0. || v.height <= 0. {
            return [0.; 2];
        }
        [
            self.physical[0] as f32 / v.width,
            self.physical[1] as f32 / v.height,
        ]
    }

    pub(crate) fn viewport(self) -> Bounds {
        let [w, h] = self.physical;
        if w == 0 || h == 0 || self.logical.width <= 0. || self.logical.height <= 0. {
            return Bounds::default();
        }
        Bounds([0., 0., self.logical.width, self.logical.height])
    }

    /// Outward rounding is done only after intersection, never on an empty box.
    pub fn scissor(self, logical: Bounds) -> [u32; 4] {
        let Some(r) = self.viewport().intersection(logical) else {
            return [0; 4];
        };
        let [x, y, w, h] = r.scaled(self.scale()).0;
        let [pw, ph] = self.physical;
        let x0 = (x.floor() as u32).min(pw);
        let y0 = (y.floor() as u32).min(ph);
        let x1 = ((x + w).ceil() as u32).min(pw);
        let y1 = ((y + h).ceil() as u32).min(ph);
        [x0, y0, x1 - x0, y1 - y0]
    }

    pub fn project(self, slot: &CanvasSlotInfo) -> PhysicalSlot<'_> {
        let rect = Bounds::from(slot.rect);
        let clip = slot.clip_rect.map_or(self.viewport(), Bounds::from);
        let visible = rect.intersection(clip).filter(|_| slot.visible);
        PhysicalSlot {
            slot,
            rect: rect.scaled(self.scale()),
            clip_rect: slot.clip_rect.map(|r| Bounds::from(r).scaled(self.scale())),
            scissor: visible.map_or([0; 4], |v| self.scissor(v)),
        }
    }
}

/// Keep the uncut destination for projection; scissor only the visible part.
#[derive(Clone, Copy, Debug)]
pub struct PhysicalSlot<'a> {
    pub slot: &'a CanvasSlotInfo,
    pub rect: Bounds,
    pub clip_rect: Option<Bounds>,
    pub scissor: [u32; 4],
}

/// `[x, y, width, height]`, origin at top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds(pub [f32; 4]);

impl From<LayoutBox> for Bounds {
    fn from(r: LayoutBox) -> Self {
        Self([r.x, r.y, r.width, r.height])
    }
}

impl Bounds {
    pub(crate) fn scaled(self, [sx, sy]: [f32; 2]) -> Self {
        let [x, y, w, h] = self.0;
        Self([x * sx, y * sy, w * sx, h * sy])
    }

    pub(crate) fn expand(self, dx: f32, dy: f32, pad: f32) -> Self {
        let [x, y, w, h] = self.0;
        Self([x + dx - pad, y + dy - pad, w + 2. * pad, h + 2. * pad])
    }

    pub(crate) fn intersection(self, other: Self) -> Option<Self> {
        let [x, y, w, h] = self.0;
        let [l, t, a, b] = other.0;
        let (x0, y0) = (x.max(l), y.max(t));
        let (x1, y1) = ((x + w).min(l + a), (y + h).min(t + b));
        (x1 > x0 && y1 > y0).then_some(Self([x0, y0, x1 - x0, y1 - y0]))
    }

    pub(crate) fn world(self, tf: Affine2D) -> Self {
        let [x, y, w, h] = self.0;
        if w <= 0. || h <= 0. {
            return Self::default();
        }
        let (x, y) = tf.transform_point(x, y);
        let (ax, ay, bx, by) = (tf.a * w, tf.b * w, tf.c * h, tf.d * h);
        Self([
            x + ax.min(0.) + bx.min(0.),
            y + ay.min(0.) + by.min(0.),
            ax.abs() + bx.abs(),
            ay.abs() + by.abs(),
        ])
    }

    // AABB is sufficient for scissors. For rotated quads, test the other
    // two separating axes too, so a clipped corner cannot pin a glyph.
    pub(crate) fn visible(self, tf: Affine2D, clip: Self) -> bool {
        if self.world(tf).intersection(clip).is_none() {
            return false;
        }
        let Some(inv) = tf.try_inverse() else {
            return false;
        };
        tf.is_axis_aligned() || clip.world(inv).intersection(self).is_some()
    }
}
