use crate::{
    Bounds, Error, GradientColorSpace, Kind, UiInstance,
    css::{ComputedBorder, CssColor, ImageRect, NineSlice, value::GradientStop},
    dom::DisplayCommand as Cmd,
    emit::{Source, State},
    frame::UiSurfaceImage,
};
use std::collections::HashMap;

type Queue = Vec<(Source, UiInstance)>;

// Image flags: only these exterior edges receive coverage AA (see ui.slang).
const LEFT: u32 = 1;
const RIGHT: u32 = 2;
const TOP: u32 = 4;
const BOTTOM: u32 = 8;

pub(crate) fn paint(
    state: State,
    cmd: &Cmd,
    images: &HashMap<String, UiSurfaceImage>,
    out: &mut Queue,
) -> Result<(), Error> {
    match cmd {
        Cmd::Rect {
            rect,
            color,
            radius,
        } => {
            if color.a > 0. && state.visible((*rect).into()) {
                let mut item = state.quad(Kind::Panel, (*rect).into(), *color);
                item.radius = *radius;
                out.push((Source::Solid, item));
            }
        }
        Cmd::Border { rect, border } => border_sides(state, (*rect).into(), border, out),
        Cmd::Outline {
            rect,
            width,
            offset,
            color,
            radius,
        } => {
            let pad = width + offset;
            let bounds = Bounds::from(*rect).expand(0., 0., pad);
            if color.a > 0. && state.visible(bounds) {
                let mut item = state.quad(Kind::Border, bounds, *color);
                item.widths = [*width; 4];
                item.radius = radius.map(|r| (r + pad).max(0.));
                out.push((Source::Solid, item));
            }
        }
        Cmd::BoxShadow {
            rect,
            radius,
            shadow: s,
        } => {
            let mut bounds = Bounds::from(*rect);
            if !s.inset {
                bounds = bounds.expand(s.offset_x, s.offset_y, s.spread + s.blur);
            }
            if s.color.a > 0. && state.visible(bounds) {
                let mut item = state.quad(Kind::Shadow, (*rect).into(), s.color);
                item.radius = *radius;
                item.flags = u32::from(s.inset);
                item.effect = [s.offset_x, s.offset_y, s.blur, s.spread];
                out.push((Source::Solid, item));
            }
        }
        Cmd::LinearGradient {
            rect,
            gradient,
            radius,
        } => {
            if state.visible((*rect).into()) {
                let mut item = state.quad(Kind::Gradient, (*rect).into(), CssColor::WHITE);
                item.radius = *radius;
                let angle = gradient.angle_deg;
                // Match the parser's cardinal tolerance. Even a tiny residual
                // along the long side can shift an entire short stop interval.
                let [x, y] = if pipit_css::is_axis_aligned_angle(angle) {
                    let quadrant = (angle.rem_euclid(360.) / 90.).round() as usize % 4;
                    [[0., -1.], [1., 0.], [0., 1.], [-1., 0.]][quadrant]
                } else {
                    let (sin, cos) = angle.to_radians().sin_cos();
                    [sin, -cos]
                };
                item.effect = [x, y, 0., 0.];
                segments(state, item, &gradient.stops, out);
            }
        }
        Cmd::RadialGradient {
            rect,
            gradient,
            radius,
        } => {
            if state.visible((*rect).into()) {
                let [w, h] = [rect.width * 0.5, rect.height * 0.5];
                let x = w * gradient.anchor[0] + gradient.offset[0];
                let y = -h * gradient.anchor[1] + gradient.offset[1];
                let closest = (w - x.abs()).min(h - y.abs()).max(0.);
                let mut item = state.quad(Kind::Gradient, (*rect).into(), CssColor::WHITE);
                item.radius = *radius;
                item.flags = 1;
                item.effect = [x, y, 0., 0.];
                item.widths[0] = closest;
                item.widths[1] = f32::from(gradient.color_space == GradientColorSpace::Linear);
                segments(state, item, &gradient.stops, out);
            }
        }
        Cmd::Image {
            rect,
            src,
            image_rect,
            tint,
            ..
        }
        | Cmd::NineSlice {
            rect,
            src,
            image_rect,
            tint,
            ..
        } => {
            if tint.a <= 0. || !state.visible((*rect).into()) {
                return Ok(());
            }
            let tile = Tile::resolve(images, src, *image_rect)?;
            let mut item = state.quad(Kind::Image, (*rect).into(), *tint);
            if let Cmd::Image { radius, .. } = cmd {
                item.flags = LEFT | RIGHT | TOP | BOTTOM;
                item.radius = *radius;
                item.uv = tile.uv;
                out.push((tile.source, item));
            } else if let Cmd::NineSlice { slice, .. } = cmd {
                tile.slice(state, item, *slice, out);
            }
        }
        Cmd::CustomSlot { .. }
        | Cmd::TextRun { .. }
        | Cmd::PushOpacity(_)
        | Cmd::PopOpacity
        | Cmd::PushTransform { .. }
        | Cmd::PopTransform
        | Cmd::PushClip { .. }
        | Cmd::PopClip => unreachable!("handled by traversal"),
    }
    Ok(())
}

fn border_sides(state: State, rect: Bounds, b: &ComputedBorder, out: &mut Queue) {
    if !state.visible(rect) {
        return;
    }
    let widths = [b.top_width, b.right_width, b.bottom_width, b.left_width];
    let colors = [b.top_color, b.right_color, b.bottom_color, b.left_color];
    let uniform = colors.iter().all(|c| *c == colors[0]);
    for (side, color) in colors.into_iter().enumerate() {
        if widths[side] > 0. && color.a > 0. {
            let mut item = state.quad(Kind::Border, rect, color);
            item.widths = widths;
            item.radius = b.radius;
            if !uniform {
                item.flags = side as u32 + 1;
            }
            out.push((Source::Solid, item));
            if uniform {
                break;
            }
        }
    }
}

// Keep full geometry and use disjoint gradient-coordinate intervals, so
// corners are rounded once even for a stop in the middle of a corner.
fn segments(state: State, mut item: UiInstance, stops: &[GradientStop], out: &mut Queue) {
    let Some(first) = stops.first() else { return };
    let mut segment = |start: f32, end: f32, a: CssColor, b: CssColor| {
        if end > start && (a.a > 0. || b.a > 0.) {
            item.color = state.tint(a);
            item.secondary = state.tint(b);
            item.effect[2] = start;
            item.effect[3] = end;
            out.push((Source::Solid, item));
        }
    };
    let mut anchor = 0;
    let mut pos = first.position.unwrap_or(0.).clamp(0., 1.);
    segment(0., pos, first.color, first.color);
    for (i, stop) in stops.iter().enumerate().skip(1) {
        if stop.position.is_none() && i + 1 < stops.len() {
            continue;
        }
        let end = stop.position.unwrap_or(1.).clamp(pos, 1.);
        let base = pos;
        for j in anchor + 1..=i {
            let next = if j == i {
                end
            } else {
                base + (end - base) * (j - anchor) as f32 / (i - anchor) as f32
            };
            segment(pos, next, stops[j - 1].color, stops[j].color);
            pos = next;
        }
        anchor = i;
    }
    segment(pos, 1., stops[anchor].color, stops[anchor].color);
}

struct Tile {
    source: Source,
    uv: [f32; 4],
    size: [f32; 2],
}

// Adding a tiny positive offset to a full image can round back to the
// limit even in f64. Subtract the larger operand where the bound is tight.
fn within_image(start: f64, length: f64, limit: f64) -> bool {
    let hi = start.max(length);
    let lo = start.min(length);
    (0.0..limit).contains(&start) && length > 0. && hi <= limit && lo <= limit - hi
}

impl Tile {
    fn resolve(
        images: &HashMap<String, UiSurfaceImage>,
        src: &str,
        region: Option<ImageRect>,
    ) -> Result<Self, Error> {
        let &UiSurfaceImage { image, rect } = images
            .get(src)
            .ok_or_else(|| Error::MissingImage(src.into()))?;
        let [w, h] = image.size.map(f64::from);
        // Explicit CSS coordinates override a registration's atlas default.
        let [x, y, a, b] = region
            .map(|r| [r.x, r.y, r.width, r.height])
            .or_else(|| rect.map(|r| r.0))
            .map_or([0., 0., w, h], |r| r.map(f64::from));
        if !within_image(x, a, w) || !within_image(y, b, h) {
            return Err(Error::InvalidImage(src.into()));
        }
        // Even a region inside the image can collapse after conversion to GPU UVs.
        let uv = [x / w, y / h, (x + a) / w, (y + b) / h].map(|n| n as f32);
        if uv[2] <= uv[0] || uv[3] <= uv[1] {
            return Err(Error::InvalidImage(src.into()));
        }
        Ok(Self {
            source: Source::Image(image.id),
            uv,
            size: [a as f32, b as f32],
        })
    }

    fn slice(self, state: State, mut item: UiInstance, s: NineSlice, out: &mut Queue) {
        let [x, y, w, h] = item.rect;
        let [u, v, right, bottom] = self.uv;
        let scale = fit(w, s.left + s.right).min(fit(h, s.top + s.bottom));
        let xs = [x, x + scale * s.left, x + w - scale * s.right, x + w];
        let ys = [y, y + scale * s.top, y + h - scale * s.bottom, y + h];
        let us = uv_cuts(u, right, self.size[0], s.left, s.right);
        let vs = uv_cuts(v, bottom, self.size[1], s.top, s.bottom);
        for row in 0..3 {
            for col in 0..3 {
                if !s.fill && row == 1 && col == 1 {
                    continue;
                }
                item.rect = [
                    xs[col],
                    ys[row],
                    xs[col + 1] - xs[col],
                    ys[row + 1] - ys[row],
                ];
                if state.visible(Bounds(item.rect)) {
                    // Empty source bands paint nothing, even with `fill` and a
                    // non-empty destination. Ordered bounds against the finite
                    // parent also reject NaN, infinity and rounded-away cuts.
                    let uv = [us[col], vs[row], us[col + 1], vs[row + 1]];
                    let [u0, v0, u1, v1] = uv;
                    if !(u <= u0 && u0 < u1 && u1 <= right && v <= v0 && v0 < v1 && v1 <= bottom) {
                        continue;
                    }
                    // Compare cuts, not indices: a zero-width outer band can
                    // leave the middle band touching the real silhouette.
                    let edge = |outer, bit| if outer { bit } else { 0 };
                    item.flags = edge(xs[col] == xs[0], LEFT)
                        | edge(xs[col + 1] == xs[3], RIGHT)
                        | edge(ys[row] == ys[0], TOP)
                        | edge(ys[row + 1] == ys[3], BOTTOM);
                    item.uv = uv;
                    out.push((self.source, item));
                }
            }
        }
    }
}

fn fit(available: f32, total: f32) -> f32 {
    if total > available {
        available / total
    } else {
        1.
    }
}

fn uv_cuts(lo: f32, hi: f32, size: f32, a: f32, b: f32) -> [f32; 4] {
    let total = f64::from(a) + f64::from(b);
    if total >= f64::from(size) {
        // Fit both edges to one shared cut, never a rounding-sized center.
        let cut = if a <= 0. {
            lo
        } else if b <= 0. || f64::from(a) >= total {
            hi
        } else {
            let cut = f64::from(lo) + (f64::from(hi) - f64::from(lo)) * (f64::from(a) / total);
            (cut as f32).clamp(lo, hi)
        };
        return [lo, cut, cut, hi];
    }
    let unit = (hi - lo) / size;
    [lo, lo + a * unit, hi - b * unit, hi]
}
