//! CSS value parsers (`Length`, `Dimension`, `calc()`, `linear-gradient()`, `transform`).

use super::calc_parse::{parse_calc_expr, strip_call};
use super::*;
use crate::{CssError, SourceLoc, color::parse_color};

/// Parse a finite `f32`, rejecting `NaN`, `inf`, `-inf`, and `infinity`.
pub(crate) fn parse_finite_f32(s: &str) -> Option<f32> {
    s.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Split top-level whitespace-separated CSS value terms (respecting parentheses and quotes).
pub fn split_terms(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut depth = 0u32;
    let mut quote: Option<u8> = None;
    let mut start: Option<usize> = None;
    for (i, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => {
                if start.is_none() {
                    start = Some(i);
                }
                quote = Some(b);
            }
            b'(' => {
                if start.is_none() {
                    start = Some(i);
                }
                depth += 1;
            }
            b')' => depth = depth.saturating_sub(1),
            _ if b.is_ascii_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    out.push(&raw[s..i]);
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(i);
                }
            }
        }
    }
    if let Some(s) = start {
        out.push(&raw[s..]);
    }
    out
}

/// Split top-level comma-separated CSS segments (respecting parentheses and quotes).
pub fn split_commas(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut depth = 0u32;
    let mut quote: Option<u8> = None;
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push(raw[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = raw[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

pub fn parse_length(raw: &str, loc: &SourceLoc) -> Result<Length, CssError> {
    let s = raw.trim();
    if s == "0" || s == "+0" || s == "-0" {
        return Ok(Length::ZERO);
    }
    let suffixes: &[(&str, LengthUnit)] = &[
        ("vmin", LengthUnit::VMin),
        ("vmax", LengthUnit::VMax),
        ("rem", LengthUnit::Rem),
        ("px", LengthUnit::Px),
        ("vw", LengthUnit::Vw),
        ("vh", LengthUnit::Vh),
        ("fr", LengthUnit::Fr),
        ("%", LengthUnit::Percent),
    ];
    let lower = s.to_ascii_lowercase();
    for &(suffix, unit) in suffixes {
        if let Some(num) = lower.strip_suffix(suffix)
            && let Some(val) = parse_finite_f32(num)
        {
            return Ok(Length { value: val, unit });
        }
    }
    Err(CssError::new(
        loc.file.clone(),
        loc.line,
        loc.col,
        format!("invalid length '{s}'"),
    ))
}

pub fn parse_dimension(raw: &str, loc: &SourceLoc) -> Result<Dimension, CssError> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("auto") {
        return Ok(Dimension::Auto);
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("calc(")
        || lower.starts_with("min(")
        || lower.starts_with("max(")
        || lower.starts_with("clamp(")
        || lower.starts_with("env(")
    {
        return Ok(Dimension::Calc(parse_calc_expr(s, loc)?));
    }
    Ok(Dimension::Length(parse_length(s, loc)?))
}

pub fn parse_duration_ms(raw: &str, loc: &SourceLoc) -> Result<f32, CssError> {
    let lower = raw.trim().to_ascii_lowercase();
    if let Some(ms) = lower.strip_suffix("ms") {
        return parse_finite_f32(ms).ok_or_else(|| {
            CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("bad time '{raw}'"),
            )
        });
    }
    if let Some(sec) = lower.strip_suffix('s') {
        let v = parse_finite_f32(sec)
            .map(|v| v * 1000.0)
            .filter(|v| v.is_finite())
            .ok_or_else(|| {
                CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("bad time '{raw}'"),
                )
            })?;
        return Ok(v);
    }
    if lower == "0" {
        return Ok(0.0);
    }
    Err(CssError::new(
        loc.file.clone(),
        loc.line,
        loc.col,
        format!("invalid duration '{raw}'"),
    ))
}

pub fn parse_timing_function(raw: &str, loc: &SourceLoc) -> Result<TimingFunction, CssError> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "linear" => Ok(TimingFunction::Linear),
        "ease" => Ok(TimingFunction::Ease),
        "ease-in" => Ok(TimingFunction::EaseIn),
        "ease-out" => Ok(TimingFunction::EaseOut),
        "ease-in-out" => Ok(TimingFunction::EaseInOut),
        _ => {
            if let Some(inner) = strip_call(&lower, "cubic-bezier") {
                let parts = split_commas(inner);
                if parts.len() == 4 {
                    let nums: Option<Vec<f32>> =
                        parts.iter().map(|p| parse_finite_f32(p)).collect();
                    if let Some(n) = nums {
                        return Ok(TimingFunction::CubicBezier(n[0], n[1], n[2], n[3]));
                    }
                }
            }
            Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("unsupported timing function '{raw}'"),
            ))
        }
    }
}

/// Shared angle tolerance (degrees) for classifying axis-aligned linear gradients consistently
/// across CSS parsing (`pipit-css`) and GPU emission (`pipit-2d`).
pub const AXIS_ALIGNED_EPS: f32 = 1e-2;

/// Returns `true` when `angle_deg` is within [`AXIS_ALIGNED_EPS`] of a cardinal axis
/// (`0°`, `90°`, `180°`, `270°`, modulo `360°`).
pub fn is_axis_aligned_angle(angle_deg: f32) -> bool {
    let rem = angle_deg.rem_euclid(90.0);
    rem < AXIS_ALIGNED_EPS || (90.0 - rem) < AXIS_ALIGNED_EPS
}

pub fn parse_linear_gradient(raw: &str, loc: &SourceLoc) -> Result<LinearGradient, CssError> {
    let Some(inner) = strip_call(raw.trim(), "linear-gradient") else {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("expected linear-gradient(...), got '{raw}'"),
        ));
    };
    let parts = split_commas(inner);
    if parts.len() < 2 {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "linear-gradient() requires at least 2 color stops",
        ));
    }
    let mut angle_deg = 180.0;
    let mut idx = 0;
    if let Some(deg) = try_parse_gradient_dir(parts[0]) {
        angle_deg = deg;
        idx = 1;
    }
    let mut stops = Vec::new();
    for part in &parts[idx..] {
        let terms = split_terms(part);
        if terms.is_empty() {
            continue;
        }
        let color = parse_color(terms[0], loc)?;
        if terms.len() > 2 {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("invalid linear-gradient stop '{part}'"),
            ));
        }
        let position = if let Some(pos) = terms.get(1) {
            let p = pos
                .strip_suffix('%')
                .and_then(parse_finite_f32)
                .ok_or_else(|| {
                    CssError::new(
                        loc.file.clone(),
                        loc.line,
                        loc.col,
                        format!("unsupported linear-gradient stop position '{pos}' (only %)"),
                    )
                })?;
            Some((p / 100.0).clamp(0.0, 1.0))
        } else {
            None
        };
        stops.push(GradientStop { color, position });
    }
    if stops.len() < 2 {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "linear-gradient() requires at least 2 color stops",
        ));
    }
    let axis_aligned = is_axis_aligned_angle(angle_deg);
    let has_non_zero_start = stops[0].position.is_some_and(|p| p > 1e-4);
    if !axis_aligned && (stops.len() > 2 || has_non_zero_start) {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "angled linear-gradient() with >2 stops or non-zero start stop is not supported in Wave 1",
        ));
    }
    Ok(LinearGradient { angle_deg, stops })
}

fn try_parse_gradient_dir(s: &str) -> Option<f32> {
    let lower = s.trim().to_ascii_lowercase();
    if let Some(d) = lower.strip_suffix("deg") {
        return parse_finite_f32(d);
    }
    if let Some(r) = lower.strip_suffix("rad") {
        return parse_finite_f32(r)
            .map(f32::to_degrees)
            .filter(|v| v.is_finite());
    }
    if let Some(t) = lower.strip_suffix("turn") {
        return parse_finite_f32(t)
            .map(|v| v * 360.0)
            .filter(|v| v.is_finite());
    }
    match lower.as_str() {
        "to top" => Some(0.0),
        "to right" => Some(90.0),
        "to bottom" => Some(180.0),
        "to left" => Some(270.0),
        "to top right" | "to right top" => Some(45.0),
        "to bottom right" | "to right bottom" => Some(135.0),
        "to bottom left" | "to left bottom" => Some(225.0),
        "to top left" | "to left top" => Some(315.0),
        _ => None,
    }
}

pub fn parse_url(raw: &str, loc: &SourceLoc) -> Result<String, CssError> {
    let Some(inner) = strip_call(raw.trim(), "url") else {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("expected url(...), got '{raw}'"),
        ));
    };
    let s = inner.trim().trim_matches('"').trim_matches('\'').to_owned();
    if s.is_empty() {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "empty url() path",
        ));
    }
    Ok(s)
}

fn parse_scale_factor(raw: &str, term: &str, loc: &SourceLoc) -> Result<f32, CssError> {
    parse_finite_f32(raw).ok_or_else(|| {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("bad scale '{term}'"),
        )
    })
}

fn split_one_or_two_args<'a>(
    inner: &'a str,
    fn_name: &str,
    term: &str,
    loc: &SourceLoc,
) -> Result<(&'a str, Option<&'a str>), CssError> {
    let args = split_commas(inner);
    match args.as_slice() {
        [a] => Ok((a, None)),
        [a, b] => Ok((a, Some(b))),
        _ => Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("{fn_name}() expects 1 or 2 arguments: '{term}'"),
        )),
    }
}

pub fn parse_transform(raw: &str, loc: &SourceLoc) -> Result<Vec<TransformOp>, CssError> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let mut ops = Vec::new();
    for term in split_terms(trimmed) {
        if let Some(inner) = strip_call(term, "translate") {
            let (ax, ay) = split_one_or_two_args(inner, "translate", term, loc)?;
            let x = parse_dimension(ax, loc)?;
            let y = match ay {
                Some(v) => parse_dimension(v, loc)?,
                None => Dimension::Length(Length::ZERO),
            };
            ops.push(TransformOp::Translate(x, y));
        } else if let Some(inner) = strip_call(term, "translateX") {
            ops.push(TransformOp::TranslateX(parse_dimension(inner, loc)?));
        } else if let Some(inner) = strip_call(term, "translateY") {
            ops.push(TransformOp::TranslateY(parse_dimension(inner, loc)?));
        } else if let Some(inner) = strip_call(term, "scale") {
            let (asx, asy) = split_one_or_two_args(inner, "scale", term, loc)?;
            let sx = parse_scale_factor(asx, term, loc)?;
            let sy = match asy {
                Some(v) => parse_scale_factor(v, term, loc)?,
                None => sx,
            };
            ops.push(TransformOp::Scale(sx, sy));
        } else if let Some(inner) = strip_call(term, "scaleX") {
            ops.push(TransformOp::ScaleX(parse_scale_factor(inner, term, loc)?));
        } else if let Some(inner) = strip_call(term, "scaleY") {
            ops.push(TransformOp::ScaleY(parse_scale_factor(inner, term, loc)?));
        } else if let Some(inner) = strip_call(term, "rotate") {
            let lower = inner.to_ascii_lowercase();
            let deg = if let Some(d) = lower.strip_suffix("deg") {
                parse_finite_f32(d)
            } else if let Some(r) = lower.strip_suffix("rad") {
                parse_finite_f32(r)
                    .map(f32::to_degrees)
                    .filter(|v| v.is_finite())
            } else if let Some(t) = lower.strip_suffix("turn") {
                parse_finite_f32(t)
                    .map(|v| v * 360.0)
                    .filter(|v| v.is_finite())
            } else if lower == "0" {
                Some(0.0)
            } else {
                None
            };
            let deg = deg.ok_or_else(|| {
                CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("bad rotate '{term}'"),
                )
            })?;
            ops.push(TransformOp::RotateDeg(deg));
        } else {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("unsupported transform operation '{term}'"),
            ));
        }
    }
    Ok(ops)
}
