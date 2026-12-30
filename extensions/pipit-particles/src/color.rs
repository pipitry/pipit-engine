//! Color knots are uniformly spaced over normalized particle age. Keep the
//! original knot spacing (even for very narrow peaks), not a coarser time grid.

pub(crate) fn mix([a, b]: [f32; 2], t: f32) -> f32 {
    a + (b - a) * t
}

pub(crate) fn interval(count: usize, t: f32) -> (usize, f32) {
    let position = t * (count - 1) as f32;
    let i = (position as usize).min(count - 2);
    (i, position - i as f32)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn tint(seed: [f32; 4], curve: [f32; 4], fade: [f32; 2], progress: f32) -> [f32; 4] {
    let mut color = std::array::from_fn(|i| seed[i] * curve[i]);
    if fade[0] > 0.0 {
        color[3] *= smoothstep(0.0, fade[0], progress);
    }
    if fade[1] < 1.0 {
        color[3] *= 1.0 - smoothstep(fade[1], 1.0, progress);
    }
    color
}

/// Immutable, four-byte knots with independent channel ranges, including HDR.
/// A constant curve stores its exact color and no knots. Baked once, not per frame.
#[derive(Debug)]
pub struct ColorLut {
    peak: [f32; 4],
    knots: Box<[[u8; 4]]>,
}

impl ColorLut {
    pub(crate) fn bake(curve: &[[f32; 4]]) -> Self {
        if curve.iter().all(|&color| color == curve[0]) {
            return Self {
                peak: curve[0],
                knots: Box::default(),
            };
        }
        let peak = curve.iter().fold([0.0_f32; 4], |max, v| {
            std::array::from_fn(|i| max[i].max(v[i]))
        });
        let knots = curve
            .iter()
            .map(|v| {
                std::array::from_fn(|i| {
                    if peak[i] == 0.0 {
                        0
                    } else {
                        (v[i] / peak[i] * 255.0).round() as u8
                    }
                })
            })
            .collect();
        Self { peak, knots }
    }

    /// Empty for a constant table. Otherwise one RGBA8 entry per authored knot.
    pub fn knots(&self) -> &[[u8; 4]] {
        &self.knots
    }

    /// Straight authored color, before initializer tint and fade. Finite ages
    /// outside the lifetime clamp to the first or last sample.
    pub fn sample(&self, progress: f32) -> [f32; 4] {
        if self.knots.is_empty() {
            return self.peak;
        }
        let (i, t) = interval(self.knots.len(), progress.clamp(0.0, 1.0));
        let a = self.knots[i].map(f32::from);
        let b = self.knots[i + 1].map(f32::from);
        std::array::from_fn(|c| mix([a[c], b[c]], t) / 255.0 * self.peak[c])
    }
}
