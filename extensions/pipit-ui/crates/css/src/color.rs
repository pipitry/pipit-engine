//! CSS color representation and parsing (`#hex`, `rgb()`, `rgba()`, `oklch()`, keywords).

use crate::{CssError, SourceLoc};
use serde::{Deserialize, Serialize};

/// An sRGBA color in `0.0..=1.0` component range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CssColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl CssColor {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };

    pub const fn srgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Format as CSS `rgba(...)` string for StyleTrace display.
    pub fn to_css_string(self) -> String {
        let r = (self.r.clamp(0.0, 1.0) * 255.0).round() as u8;
        let g = (self.g.clamp(0.0, 1.0) * 255.0).round() as u8;
        let b = (self.b.clamp(0.0, 1.0) * 255.0).round() as u8;
        if (self.a - 1.0).abs() < 1e-4 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("rgba({r}, {g}, {b}, {:.3})", self.a.clamp(0.0, 1.0))
        }
    }
}

/// Parse a CSS color string (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`,
/// `oklch()`, `transparent`, `black`, `white`).
pub fn parse_color(raw: &str, loc: &SourceLoc) -> Result<CssColor, CssError> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        return parse_hex(hex, loc);
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "transparent" | "none" => return Ok(CssColor::TRANSPARENT),
        "black" => return Ok(CssColor::BLACK),
        "white" => return Ok(CssColor::WHITE),
        _ => {}
    }
    if let Some(inner) = strip_func(&lower, "rgba").or_else(|| strip_func(&lower, "rgb")) {
        return parse_rgb_func(inner, loc);
    }
    if let Some(inner) = strip_func(&lower, "oklch") {
        return parse_oklch_func(inner, loc);
    }
    Err(CssError::new(
        loc.file.clone(),
        loc.line,
        loc.col,
        format!("invalid color value '{trimmed}'"),
    ))
}

fn strip_func<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    s.strip_prefix(name)
        .and_then(|rest| rest.trim_start().strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
}

fn parse_hex(hex: &str, loc: &SourceLoc) -> Result<CssColor, CssError> {
    let err = || {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("invalid hex color '#{hex}'"),
        )
    };
    let nibble = |c: u8| -> Result<u8, CssError> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => Err(err()),
        }
    };
    let bytes = hex.as_bytes();
    match bytes.len() {
        3 | 4 => {
            let r = nibble(bytes[0])? * 17;
            let g = nibble(bytes[1])? * 17;
            let b = nibble(bytes[2])? * 17;
            let a = if bytes.len() == 4 {
                nibble(bytes[3])? * 17
            } else {
                255
            };
            Ok(CssColor::srgba(
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ))
        }
        6 | 8 => {
            let pair = |i: usize| Ok(nibble(bytes[i])? * 16 + nibble(bytes[i + 1])?);
            let r = pair(0)?;
            let g = pair(2)?;
            let b = pair(4)?;
            let a = if bytes.len() == 8 { pair(6)? } else { 255 };
            Ok(CssColor::srgba(
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ))
        }
        _ => Err(err()),
    }
}

fn split_alpha_part(inner: &str) -> (&str, Option<&str>) {
    match inner.split_once('/') {
        Some((l, r)) => (l.trim(), Some(r.trim())),
        None => (inner.trim(), None),
    }
}

fn parse_rgb_channel(s: &str, loc: &SourceLoc) -> Result<f32, CssError> {
    let (raw, divisor) = match s.strip_suffix('%') {
        Some(pct) => (pct, 100.0),
        None => (s, 255.0),
    };
    let v: f32 = crate::value::parse_finite_f32(raw).ok_or_else(|| {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("bad rgb '{s}'"),
        )
    })?;
    Ok((v / divisor).clamp(0.0, 1.0))
}

fn parse_rgb_func(inner: &str, loc: &SourceLoc) -> Result<CssColor, CssError> {
    let (channels_part, alpha_part) = split_alpha_part(inner);
    let parts: Vec<&str> = if channels_part.contains(',') {
        channels_part.split(',').map(str::trim).collect()
    } else {
        channels_part.split_whitespace().collect()
    };
    let (rgb_parts, alpha_str) = match (parts.len(), alpha_part) {
        (3, a) => (&parts[..3], a),
        (4, None) => (&parts[..3], Some(parts[3])),
        _ => {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("rgb()/rgba() expects 3 or 4 arguments, got '{inner}'"),
            ));
        }
    };
    let a = match alpha_str {
        Some(s) => parse_alpha(s, loc)?,
        None => 1.0,
    };
    Ok(CssColor::srgba(
        parse_rgb_channel(rgb_parts[0], loc)?,
        parse_rgb_channel(rgb_parts[1], loc)?,
        parse_rgb_channel(rgb_parts[2], loc)?,
        a,
    ))
}

fn parse_oklch_func(inner: &str, loc: &SourceLoc) -> Result<CssColor, CssError> {
    let (lch_part, alpha_part) = split_alpha_part(inner);
    let parts: Vec<&str> = lch_part.split_whitespace().collect();
    if parts.len() != 3 {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("oklch() expects L C H [/ A], got '{inner}'"),
        ));
    }
    let parse_num = |s: &str| -> Result<f32, CssError> {
        crate::value::parse_finite_f32(s).ok_or_else(|| {
            CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("invalid oklch component '{s}'"),
            )
        })
    };
    let l = if let Some(p) = parts[0].strip_suffix('%') {
        parse_num(p)? / 100.0
    } else {
        parse_num(parts[0])?
    };
    let c = if let Some(p) = parts[1].strip_suffix('%') {
        parse_num(p)? * 0.004
    } else {
        parse_num(parts[1])?
    };
    let h_deg = if let Some(d) = parts[2].strip_suffix("deg") {
        parse_num(d)?
    } else if let Some(r) = parts[2].strip_suffix("rad") {
        parse_num(r)?.to_degrees()
    } else if let Some(t) = parts[2].strip_suffix("turn") {
        parse_num(t)? * 360.0
    } else {
        parse_num(parts[2])?
    };
    let alpha = match alpha_part {
        Some(s) => parse_alpha(s, loc)?,
        None => 1.0,
    };
    let non_finite_err = || {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("non-finite oklch() value '{inner}'"),
        )
    };
    if !l.is_finite() || !c.is_finite() || !h_deg.is_finite() {
        return Err(non_finite_err());
    }
    let h_rad = h_deg.to_radians();
    let a_lab = c * h_rad.cos();
    let b_lab = c * h_rad.sin();
    if !h_rad.is_finite() || !a_lab.is_finite() || !b_lab.is_finite() {
        return Err(non_finite_err());
    }
    let (r, g, b) = oklab_to_srgb(l, a_lab, b_lab).ok_or_else(non_finite_err)?;
    Ok(CssColor::srgba(r, g, b, alpha))
}

fn parse_alpha(s: &str, loc: &SourceLoc) -> Result<f32, CssError> {
    let err = || {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("invalid alpha value '{s}'"),
        )
    };
    if let Some(pct) = s.strip_suffix('%') {
        let v: f32 = crate::value::parse_finite_f32(pct).ok_or_else(err)?;
        Ok((v / 100.0).clamp(0.0, 1.0))
    } else {
        let v: f32 = crate::value::parse_finite_f32(s).ok_or_else(err)?;
        Ok(v.clamp(0.0, 1.0))
    }
}

fn oklab_to_srgb(l: f32, a: f32, b: f32) -> Option<(f32, f32, f32)> {
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let l3 = l_ * l_ * l_;
    let m3 = m_ * m_ * m_;
    let s3 = s_ * s_ * s_;
    let lin_r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let lin_g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let lin_b = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
    if !lin_r.is_finite() || !lin_g.is_finite() || !lin_b.is_finite() {
        return None;
    }
    let (r, g, b) = (
        linear_to_srgb(lin_r),
        linear_to_srgb(lin_g),
        linear_to_srgb(lin_b),
    );
    (r.is_finite() && g.is_finite() && b.is_finite()).then_some((r, g, b))
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}
