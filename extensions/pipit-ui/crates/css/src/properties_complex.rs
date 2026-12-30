//! Complex CSS property value parsers (grid tracks, shadows, transitions, animations, 9-slice).

use crate::{
    CssColor, CssError, SourceLoc,
    color::parse_color,
    value::{
        AnimationDirection, AnimationFillMode, AnimationIterationCount, AnimationSpec,
        BoxShadowSpec, Dimension, GridPlacement, GridTrack, Length, NineSlice, TextShadowSpec,
        TimingFunction, TransitionSpec, parse_dimension, parse_duration_ms, parse_length,
        parse_timing_function, split_commas, split_terms,
    },
};

const MAX_GRID_TRACK_DEPTH: u8 = 16;
const MAX_GRID_TRACKS: usize = 128;

pub(crate) fn parse_grid_tracks(raw: &str, loc: &SourceLoc) -> Result<Vec<GridTrack>, CssError> {
    parse_grid_tracks_depth(raw, loc, 0)
}

fn parse_grid_tracks_depth(
    raw: &str,
    loc: &SourceLoc,
    depth: u8,
) -> Result<Vec<GridTrack>, CssError> {
    if depth > MAX_GRID_TRACK_DEPTH {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "grid track nesting exceeds maximum depth",
        ));
    }
    if raw.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let mut tracks = Vec::new();
    for term in split_terms(raw) {
        let lower = term.to_ascii_lowercase();
        if let Some(inner) = lower
            .strip_prefix("repeat(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let parts = split_commas(inner);
            if parts.len() != 2 {
                return Err(CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("invalid repeat() '{term}'"),
                ));
            }
            let count: usize = parts[0].parse().map_err(|_| {
                CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("invalid repeat count '{}'", parts[0]),
                )
            })?;
            if count == 0 || count > MAX_GRID_TRACKS {
                return Err(CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("repeat() count {count} out of range 1..={MAX_GRID_TRACKS}"),
                ));
            }
            let repeated = parse_grid_tracks_depth(parts[1], loc, depth + 1)?;
            let expanded = repeated.len().saturating_mul(count);
            if tracks.len().saturating_add(expanded) > MAX_GRID_TRACKS {
                return Err(CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("grid track list exceeds maximum of {MAX_GRID_TRACKS} tracks"),
                ));
            }
            for _ in 0..count {
                tracks.extend(repeated.iter().cloned());
            }
        } else {
            if tracks.len() >= MAX_GRID_TRACKS {
                return Err(CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("grid track list exceeds maximum of {MAX_GRID_TRACKS} tracks"),
                ));
            }
            tracks.push(parse_single_track(term, loc, depth)?);
        }
    }
    Ok(tracks)
}

fn parse_single_track(term: &str, loc: &SourceLoc, depth: u8) -> Result<GridTrack, CssError> {
    if depth > MAX_GRID_TRACK_DEPTH {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "minmax() nesting exceeds maximum depth",
        ));
    }
    let lower = term.to_ascii_lowercase();
    match lower.as_str() {
        "auto" => Ok(GridTrack::Auto),
        "min-content" => Ok(GridTrack::MinContent),
        "max-content" => Ok(GridTrack::MaxContent),
        _ => {
            if let Some(inner) = lower
                .strip_prefix("minmax(")
                .and_then(|s| s.strip_suffix(')'))
            {
                let parts = split_commas(inner);
                if parts.len() == 2 {
                    return Ok(GridTrack::MinMax(
                        Box::new(parse_single_track(parts[0], loc, depth + 1)?),
                        Box::new(parse_single_track(parts[1], loc, depth + 1)?),
                    ));
                }
            }
            Ok(GridTrack::Length(parse_length(term, loc)?))
        }
    }
}

fn parse_grid_span(rest: &str, raw: &str, loc: &SourceLoc) -> Result<u16, CssError> {
    rest.trim().parse::<u16>().map_err(|_| {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("bad grid span '{raw}'"),
        )
    })
}

pub(crate) fn parse_grid_placement(raw: &str, loc: &SourceLoc) -> Result<GridPlacement, CssError> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("auto") {
        return Ok(GridPlacement::default());
    }
    if let Some(rest) = s.to_ascii_lowercase().strip_prefix("span") {
        return Ok(GridPlacement {
            start: None,
            end: None,
            span: Some(parse_grid_span(rest, raw, loc)?),
        });
    }
    if let Some((a, b)) = s.split_once('/') {
        let a_trim = a.trim();
        let start = if a_trim.eq_ignore_ascii_case("auto") {
            None
        } else {
            Some(a_trim.parse::<i16>().map_err(|_| {
                CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("bad grid placement start '{raw}'"),
                )
            })?)
        };
        let b_trim = b.trim();
        if b_trim.eq_ignore_ascii_case("auto") {
            return Ok(GridPlacement {
                start,
                end: None,
                span: None,
            });
        }
        if let Some(rest) = b_trim.to_ascii_lowercase().strip_prefix("span") {
            return Ok(GridPlacement {
                start,
                end: None,
                span: Some(parse_grid_span(rest, raw, loc)?),
            });
        }
        let end = b_trim.parse::<i16>().map_err(|_| {
            CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("bad grid placement end '{raw}'"),
            )
        })?;
        return Ok(GridPlacement {
            start,
            end: Some(end),
            span: None,
        });
    }
    let start = s.parse::<i16>().map_err(|_| {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("bad grid '{raw}'"),
        )
    })?;
    Ok(GridPlacement {
        start: Some(start),
        end: None,
        span: None,
    })
}

fn parse_shadow_parts(
    raw: &str,
    allow_inset: bool,
    prop_name: &str,
    loc: &SourceLoc,
) -> Result<(Vec<Dimension>, CssColor, bool), CssError> {
    let mut dims = Vec::new();
    let mut color = CssColor::BLACK;
    let mut inset = false;
    for term in split_terms(raw) {
        if allow_inset && term.eq_ignore_ascii_case("inset") {
            inset = true;
        } else if let Ok(d) = parse_dimension(term, loc) {
            dims.push(d);
        } else {
            color = parse_color(term, loc)?;
        }
    }
    if dims.len() < 2 {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("{prop_name} requires offset-x and offset-y: '{raw}'"),
        ));
    }
    Ok((dims, color, inset))
}

pub(crate) fn parse_box_shadows(
    raw: &str,
    loc: &SourceLoc,
) -> Result<Vec<BoxShadowSpec>, CssError> {
    if raw.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for item in split_commas(raw) {
        let (dims, color, inset) = parse_shadow_parts(item, true, "box-shadow", loc)?;
        if inset {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                "inset box-shadow is not supported in Wave 1",
            ));
        }
        if dims.len() > 4 {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("box-shadow accepts at most 4 lengths: '{item}'"),
            ));
        }
        out.push(BoxShadowSpec {
            offset_x: dims[0].clone(),
            offset_y: dims[1].clone(),
            blur: dims
                .get(2)
                .cloned()
                .unwrap_or(Dimension::Length(Length::ZERO)),
            spread: dims
                .get(3)
                .cloned()
                .unwrap_or(Dimension::Length(Length::ZERO)),
            color,
            inset: false,
        });
    }
    Ok(out)
}

pub(crate) fn parse_text_shadow(
    raw: &str,
    loc: &SourceLoc,
) -> Result<Option<TextShadowSpec>, CssError> {
    if raw.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let (dims, color, _) = parse_shadow_parts(raw, false, "text-shadow", loc)?;
    if dims.len() > 3 {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("text-shadow accepts at most 3 lengths: '{raw}'"),
        ));
    }
    let blur = dims
        .get(2)
        .cloned()
        .unwrap_or(Dimension::Length(Length::ZERO));
    let is_zero_blur = matches!(blur, Dimension::Length(l) if l.value == 0.0);
    if !is_zero_blur {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "non-zero text-shadow blur is not supported in Wave 1",
        ));
    }
    Ok(Some(TextShadowSpec {
        offset_x: dims[0].clone(),
        offset_y: dims[1].clone(),
        blur,
        color,
    }))
}

struct TimingFields {
    duration_ms: f32,
    delay_ms: f32,
    timing: TimingFunction,
    times_seen: u8,
}

impl Default for TimingFields {
    fn default() -> Self {
        Self {
            duration_ms: 0.0,
            delay_ms: 0.0,
            timing: TimingFunction::Ease,
            times_seen: 0,
        }
    }
}

fn consume_timing_term(
    term: &str,
    item: &str,
    kind: &str,
    loc: &SourceLoc,
    fields: &mut TimingFields,
) -> Result<bool, CssError> {
    if let Ok(ms) = parse_duration_ms(term, loc) {
        if fields.times_seen == 0 {
            fields.duration_ms = ms;
        } else if fields.times_seen == 1 {
            fields.delay_ms = ms;
        } else {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("too many durations in {kind} '{item}'"),
            ));
        }
        fields.times_seen += 1;
        return Ok(true);
    }
    if let Ok(tf) = parse_timing_function(term, loc) {
        fields.timing = tf;
        return Ok(true);
    }
    Ok(false)
}

const ALLOWED_TRANSITION_PROPS: &[&str] = &[
    "all",
    "opacity",
    "background-color",
    "color",
    "border-color",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "transform",
];

fn css_err(loc: &SourceLoc, msg: impl Into<String>) -> CssError {
    CssError::new(loc.file.clone(), loc.line, loc.col, msg)
}

pub(crate) fn parse_transitions(
    raw: &str,
    loc: &SourceLoc,
) -> Result<Vec<TransitionSpec>, CssError> {
    if raw.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    split_commas(raw)
        .into_iter()
        .map(|item| {
            let mut property: Option<String> = None;
            let mut tf = TimingFields::default();
            for term in split_terms(item) {
                if consume_timing_term(term, item, "transition", loc, &mut tf)? {
                    continue;
                }
                let lower = term.to_ascii_lowercase();
                if !ALLOWED_TRANSITION_PROPS.contains(&lower.as_str()) {
                    return Err(css_err(
                        loc,
                        format!("unsupported transition property '{term}'"),
                    ));
                }
                if property.replace(lower).is_some() {
                    return Err(css_err(
                        loc,
                        format!("duplicate transition property '{term}' in '{item}'"),
                    ));
                }
            }
            Ok(TransitionSpec {
                property: property.unwrap_or_else(|| "all".to_owned()),
                duration_ms: tf.duration_ms,
                timing: tf.timing,
                delay_ms: tf.delay_ms,
            })
        })
        .collect()
}

pub(crate) fn parse_animations(raw: &str, loc: &SourceLoc) -> Result<Vec<AnimationSpec>, CssError> {
    if raw.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for item in split_commas(raw) {
        let mut name: Option<String> = None;
        let mut tf = TimingFields::default();
        let mut iterations = AnimationIterationCount::Finite(1);
        let mut direction = AnimationDirection::Normal;
        let mut fill_mode = AnimationFillMode::None;
        for term in split_terms(item) {
            if consume_timing_term(term, item, "animation", loc, &mut tf)? {
                continue;
            }
            let lower = term.to_ascii_lowercase();
            if lower == "infinite" {
                iterations = AnimationIterationCount::Infinite;
            } else if let Ok(count) = lower.parse::<u32>() {
                iterations = AnimationIterationCount::Finite(count);
            } else {
                match lower.as_str() {
                    "normal" => direction = AnimationDirection::Normal,
                    "reverse" => direction = AnimationDirection::Reverse,
                    "alternate" => direction = AnimationDirection::Alternate,
                    "alternate-reverse" => direction = AnimationDirection::AlternateReverse,
                    "forwards" => fill_mode = AnimationFillMode::Forwards,
                    "backwards" => fill_mode = AnimationFillMode::Backwards,
                    "both" => fill_mode = AnimationFillMode::Both,
                    "none" => fill_mode = AnimationFillMode::None,
                    _ => {
                        if name.is_some() {
                            return Err(CssError::new(
                                loc.file.clone(),
                                loc.line,
                                loc.col,
                                format!("unexpected extra animation token '{term}' in '{item}'"),
                            ));
                        }
                        name = Some(term.to_owned());
                    }
                }
            }
        }
        let Some(name) = name else {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("animation missing keyframes name: '{item}'"),
            ));
        };
        out.push(AnimationSpec {
            name,
            duration_ms: tf.duration_ms,
            timing: tf.timing,
            delay_ms: tf.delay_ms,
            iterations,
            direction,
            fill_mode,
        });
    }
    Ok(out)
}

pub(crate) fn parse_nine_slice(raw: &str, loc: &SourceLoc) -> Result<NineSlice, CssError> {
    let terms = split_terms(raw);
    let mut fill = false;
    let mut nums = Vec::with_capacity(4);
    for term in terms {
        if term.eq_ignore_ascii_case("fill") {
            if fill {
                return Err(CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("duplicate 'fill' keyword in border-image-slice '{raw}'"),
                ));
            }
            fill = true;
            continue;
        }
        let val = crate::value::parse_finite_f32(term.strip_suffix("px").unwrap_or(term))
            .ok_or_else(|| {
                CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("invalid border-image-slice value '{term}'"),
                )
            })?;
        if val < 0.0 {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("border-image-slice values must be non-negative, got '{term}'"),
            ));
        }
        nums.push(val);
    }
    let (top, right, bottom, left) = match nums.as_slice() {
        [a] => (*a, *a, *a, *a),
        [v, h] => (*v, *h, *v, *h),
        [t, h, b] => (*t, *h, *b, *h),
        [t, r, b, l] => (*t, *r, *b, *l),
        _ => {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("border-image-slice expects 1-4 values, got '{raw}'"),
            ));
        }
    };
    Ok(NineSlice {
        top,
        right,
        bottom,
        left,
        fill,
    })
}
