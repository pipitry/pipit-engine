//! Longhand value parsers for validated Game CSS properties.

pub use crate::shorthands::expand_shorthand;
use crate::{
    CssError, SourceLoc,
    color::parse_color,
    properties::{BackgroundImageValue, PropertyId, PropertyValue},
    properties_complex::{
        parse_animations, parse_box_shadows, parse_grid_placement, parse_grid_tracks,
        parse_nine_slice, parse_text_shadow, parse_transitions,
    },
    value::{
        AlignContent, AlignItems, AlignSelf, BoxSizing, CursorKind, Dimension, Display,
        FlexDirection, FlexWrap, GridAutoFlow, JustifyContent, Length, Overflow, PointerEvents,
        Position, TextAlign, TextOverflow, Visibility, WhiteSpace, WordBreak, parse_dimension,
        parse_finite_f32, parse_linear_gradient, parse_transform, parse_url, split_commas,
        split_terms,
    },
};

pub fn parse_longhand_value(
    prop: &PropertyId,
    raw: &str,
    loc: &SourceLoc,
) -> Result<PropertyValue, CssError> {
    let raw = raw.trim();
    if crate::value::contains_var_call(raw) {
        crate::value::validate_var_syntax(raw, loc)?;
        return Ok(PropertyValue::VarRef(raw.to_owned()));
    }
    parse_expanded_longhand_value(prop, raw, loc)
}

pub(crate) fn parse_expanded_longhand_value(
    prop: &PropertyId,
    raw: &str,
    loc: &SourceLoc,
) -> Result<PropertyValue, CssError> {
    let raw = raw.trim();
    let lower = raw.to_ascii_lowercase();
    if let Some(val) = parse_layout_longhand(prop, raw, &lower, loc)? {
        return Ok(val);
    }
    parse_visual_longhand(prop, raw, &lower, loc)
}

fn bad_val(prop: &PropertyId, raw: &str, loc: &SourceLoc) -> CssError {
    CssError::new(
        loc.file.clone(),
        loc.line,
        loc.col,
        format!("invalid value '{raw}' for '{}'", prop.as_css_name()),
    )
}

fn parse_layout_longhand(
    prop: &PropertyId,
    raw: &str,
    lower: &str,
    loc: &SourceLoc,
) -> Result<Option<PropertyValue>, CssError> {
    let bad = || bad_val(prop, raw, loc);
    let val = match prop {
        PropertyId::Display => PropertyValue::Display(match lower {
            "flex" => Display::Flex,
            "grid" => Display::Grid,
            "block" => Display::Block,
            "none" => Display::None,
            _ => return Err(bad()),
        }),
        PropertyId::Position => PropertyValue::Position(match lower {
            "relative" => Position::Relative,
            "absolute" => Position::Absolute,
            _ => return Err(bad()),
        }),
        PropertyId::BoxSizing => PropertyValue::BoxSizing(match lower {
            "border-box" => BoxSizing::BorderBox,
            "content-box" => BoxSizing::ContentBox,
            _ => return Err(bad()),
        }),
        PropertyId::Top
        | PropertyId::Right
        | PropertyId::Bottom
        | PropertyId::Left
        | PropertyId::Width
        | PropertyId::Height
        | PropertyId::MinWidth
        | PropertyId::MinHeight
        | PropertyId::MaxWidth
        | PropertyId::MaxHeight
        | PropertyId::MarginTop
        | PropertyId::MarginRight
        | PropertyId::MarginBottom
        | PropertyId::MarginLeft
        | PropertyId::PaddingTop
        | PropertyId::PaddingRight
        | PropertyId::PaddingBottom
        | PropertyId::PaddingLeft
        | PropertyId::RowGap
        | PropertyId::ColumnGap
        | PropertyId::FlexBasis
        | PropertyId::BorderTopWidth
        | PropertyId::BorderRightWidth
        | PropertyId::BorderBottomWidth
        | PropertyId::BorderLeftWidth
        | PropertyId::BorderTopLeftRadius
        | PropertyId::BorderTopRightRadius
        | PropertyId::BorderBottomRightRadius
        | PropertyId::BorderBottomLeftRadius
        | PropertyId::OutlineWidth
        | PropertyId::OutlineOffset
        | PropertyId::FontSize
        | PropertyId::LetterSpacing => PropertyValue::Dimension(parse_dimension(raw, loc)?),
        PropertyId::AspectRatio => parse_aspect_ratio(raw, lower, prop, loc)?,
        PropertyId::FlexGrow | PropertyId::FlexShrink | PropertyId::Opacity => {
            PropertyValue::Number(parse_finite_f32(raw).ok_or_else(bad)?)
        }
        PropertyId::ZIndex => {
            if lower == "auto" {
                PropertyValue::Integer(0)
            } else {
                PropertyValue::Integer(raw.parse::<i32>().map_err(|_| bad())?)
            }
        }
        PropertyId::FlexDirection => PropertyValue::FlexDirection(match lower {
            "row" => FlexDirection::Row,
            "row-reverse" => FlexDirection::RowReverse,
            "column" => FlexDirection::Column,
            "column-reverse" => FlexDirection::ColumnReverse,
            _ => return Err(bad()),
        }),
        PropertyId::FlexWrap => PropertyValue::FlexWrap(match lower {
            "nowrap" => FlexWrap::NoWrap,
            "wrap" => FlexWrap::Wrap,
            "wrap-reverse" => FlexWrap::WrapReverse,
            _ => return Err(bad()),
        }),
        PropertyId::AlignItems | PropertyId::JustifyItems => {
            PropertyValue::AlignItems(parse_align_items(lower).ok_or_else(bad)?)
        }
        PropertyId::AlignSelf | PropertyId::JustifySelf => {
            PropertyValue::AlignSelf(parse_align_self(lower).ok_or_else(bad)?)
        }
        PropertyId::AlignContent => {
            PropertyValue::AlignContent(parse_align_content(lower).ok_or_else(bad)?)
        }
        PropertyId::JustifyContent => {
            PropertyValue::JustifyContent(parse_justify_content(lower).ok_or_else(bad)?)
        }
        PropertyId::GridTemplateColumns
        | PropertyId::GridTemplateRows
        | PropertyId::GridAutoColumns
        | PropertyId::GridAutoRows => PropertyValue::GridTracks(parse_grid_tracks(raw, loc)?),
        PropertyId::GridAutoFlow => PropertyValue::GridAutoFlow(match lower {
            "row" => GridAutoFlow::Row,
            "column" => GridAutoFlow::Column,
            "row dense" => GridAutoFlow::RowDense,
            "column dense" => GridAutoFlow::ColumnDense,
            _ => return Err(bad()),
        }),
        PropertyId::GridColumn | PropertyId::GridRow => {
            PropertyValue::GridPlacement(parse_grid_placement(raw, loc)?)
        }
        PropertyId::OverflowX | PropertyId::OverflowY => PropertyValue::Overflow(match lower {
            "visible" => Overflow::Visible,
            "clip" => Overflow::Clip,
            "hidden" => Overflow::Hidden,
            "scroll" => Overflow::Scroll,
            _ => return Err(bad()),
        }),
        _ => return Ok(None),
    };
    Ok(Some(val))
}

fn parse_aspect_ratio(
    raw: &str,
    lower: &str,
    prop: &PropertyId,
    loc: &SourceLoc,
) -> Result<PropertyValue, CssError> {
    let bad = || bad_val(prop, raw, loc);
    if lower == "auto" {
        return Ok(PropertyValue::Dimension(Dimension::Auto));
    }
    if let Some((a, b)) = raw.split_once('/') {
        let num = parse_finite_f32(a.trim()).ok_or_else(bad)?;
        let den = parse_finite_f32(b.trim()).ok_or_else(bad)?;
        if den == 0.0 || !(num / den).is_finite() {
            return Err(bad());
        }
        return Ok(PropertyValue::Number(num / den));
    }
    Ok(PropertyValue::Number(
        parse_finite_f32(raw).ok_or_else(bad)?,
    ))
}

fn parse_visual_longhand(
    prop: &PropertyId,
    raw: &str,
    lower: &str,
    loc: &SourceLoc,
) -> Result<PropertyValue, CssError> {
    let bad = || bad_val(prop, raw, loc);
    Ok(match prop {
        PropertyId::BackgroundColor
        | PropertyId::BorderTopColor
        | PropertyId::BorderRightColor
        | PropertyId::BorderBottomColor
        | PropertyId::BorderLeftColor
        | PropertyId::OutlineColor
        | PropertyId::Color => PropertyValue::Color(parse_color(raw, loc)?),
        PropertyId::BackgroundImage => {
            if lower == "none" {
                PropertyValue::BackgroundImage(BackgroundImageValue::None)
            } else if lower.starts_with("linear-gradient(") {
                PropertyValue::BackgroundImage(BackgroundImageValue::LinearGradient(
                    parse_linear_gradient(raw, loc)?,
                ))
            } else if lower.starts_with("url(") {
                PropertyValue::BackgroundImage(BackgroundImageValue::Url(parse_url(raw, loc)?))
            } else {
                return Err(bad());
            }
        }
        PropertyId::BoxShadow => PropertyValue::BoxShadows(parse_box_shadows(raw, loc)?),
        PropertyId::Visibility => PropertyValue::Visibility(match lower {
            "visible" => Visibility::Visible,
            "hidden" => Visibility::Hidden,
            _ => return Err(bad()),
        }),
        PropertyId::Transform => PropertyValue::Transform(parse_transform(raw, loc)?),
        PropertyId::TransformOrigin => parse_transform_origin(raw, loc)?,
        PropertyId::PointerEvents => PropertyValue::PointerEvents(match lower {
            "auto" => PointerEvents::Auto,
            "none" => PointerEvents::None,
            _ => return Err(bad()),
        }),
        PropertyId::Cursor => PropertyValue::Cursor(match lower {
            "auto" => CursorKind::Auto,
            "default" => CursorKind::Default,
            "pointer" => CursorKind::Pointer,
            _ => return Err(bad()),
        }),
        PropertyId::FontFamily => {
            let first = split_commas(raw)
                .first()
                .copied()
                .unwrap_or(raw)
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_owned();
            PropertyValue::String(first)
        }
        PropertyId::FontWeight => PropertyValue::FontWeight(match lower {
            "normal" => 400,
            "bold" => 700,
            _ => raw.parse::<u16>().map_err(|_| bad())?,
        }),
        PropertyId::LineHeight => {
            if lower == "normal" {
                PropertyValue::Dimension(Dimension::Auto)
            } else if let Some(n) = parse_finite_f32(raw) {
                PropertyValue::Number(n)
            } else {
                PropertyValue::Dimension(parse_dimension(raw, loc)?)
            }
        }
        PropertyId::TextAlign => PropertyValue::TextAlign(match lower {
            "left" | "start" => TextAlign::Left,
            "center" => TextAlign::Center,
            "right" | "end" => TextAlign::Right,
            "justify" => TextAlign::Justify,
            _ => return Err(bad()),
        }),
        PropertyId::WhiteSpace => PropertyValue::WhiteSpace(match lower {
            "normal" => WhiteSpace::Normal,
            "nowrap" => WhiteSpace::NoWrap,
            "pre-wrap" => WhiteSpace::PreWrap,
            _ => return Err(bad()),
        }),
        PropertyId::WordBreak => PropertyValue::WordBreak(match lower {
            "normal" => WordBreak::Normal,
            "break-all" => WordBreak::BreakAll,
            "break-word" => WordBreak::BreakWord,
            _ => return Err(bad()),
        }),
        PropertyId::TextOverflow => PropertyValue::TextOverflow(match lower {
            "clip" => TextOverflow::Clip,
            "ellipsis" => TextOverflow::Ellipsis,
            _ => return Err(bad()),
        }),
        PropertyId::TextShadow => PropertyValue::TextShadow(parse_text_shadow(raw, loc)?),
        PropertyId::Transition => PropertyValue::Transitions(parse_transitions(raw, loc)?),
        PropertyId::Animation => PropertyValue::Animations(parse_animations(raw, loc)?),
        PropertyId::BorderImageSource => {
            if lower == "none" {
                PropertyValue::BorderImageSource(None)
            } else {
                let url = parse_url(raw, loc)?;
                if url.is_empty() {
                    return Err(bad());
                }
                PropertyValue::BorderImageSource(Some(url))
            }
        }
        PropertyId::BorderImageSlice => PropertyValue::NineSlice(parse_nine_slice(raw, loc)?),
        PropertyId::Custom(_) => PropertyValue::CustomRaw(raw.to_owned()),
        _ => return Err(bad()),
    })
}

fn parse_transform_origin(raw: &str, loc: &SourceLoc) -> Result<PropertyValue, CssError> {
    let terms = split_terms(raw);
    let parse_axis = |s: &str, axis_x: bool| -> Result<Dimension, CssError> {
        match s.to_ascii_lowercase().as_str() {
            "left" if axis_x => Ok(Dimension::Length(Length::percent(0.0))),
            "right" if axis_x => Ok(Dimension::Length(Length::percent(100.0))),
            "top" if !axis_x => Ok(Dimension::Length(Length::percent(0.0))),
            "bottom" if !axis_x => Ok(Dimension::Length(Length::percent(100.0))),
            "center" => Ok(Dimension::Length(Length::percent(50.0))),
            _ => parse_dimension(s, loc),
        }
    };
    let x = parse_axis(terms.first().copied().unwrap_or("50%"), true)?;
    let y = parse_axis(terms.get(1).copied().unwrap_or("50%"), false)?;
    Ok(PropertyValue::TransformOrigin(x, y))
}

fn parse_align_items(s: &str) -> Option<AlignItems> {
    Some(match s {
        "stretch" => AlignItems::Stretch,
        "flex-start" | "start" => AlignItems::FlexStart,
        "flex-end" | "end" => AlignItems::FlexEnd,
        "center" => AlignItems::Center,
        "baseline" => AlignItems::Baseline,
        _ => return None,
    })
}

fn parse_align_self(s: &str) -> Option<AlignSelf> {
    Some(match s {
        "auto" => AlignSelf::Auto,
        "stretch" => AlignSelf::Stretch,
        "flex-start" | "start" => AlignSelf::FlexStart,
        "flex-end" | "end" => AlignSelf::FlexEnd,
        "center" => AlignSelf::Center,
        "baseline" => AlignSelf::Baseline,
        _ => return None,
    })
}

fn parse_align_content(s: &str) -> Option<AlignContent> {
    Some(match s {
        "stretch" => AlignContent::Stretch,
        "flex-start" | "start" => AlignContent::FlexStart,
        "flex-end" | "end" => AlignContent::FlexEnd,
        "center" => AlignContent::Center,
        "space-between" => AlignContent::SpaceBetween,
        "space-around" => AlignContent::SpaceAround,
        "space-evenly" => AlignContent::SpaceEvenly,
        _ => return None,
    })
}

fn parse_justify_content(s: &str) -> Option<JustifyContent> {
    Some(match s {
        "flex-start" | "start" => JustifyContent::FlexStart,
        "flex-end" | "end" => JustifyContent::FlexEnd,
        "center" => JustifyContent::Center,
        "space-between" => JustifyContent::SpaceBetween,
        "space-around" => JustifyContent::SpaceAround,
        "space-evenly" => JustifyContent::SpaceEvenly,
        "stretch" => JustifyContent::Stretch,
        _ => return None,
    })
}
