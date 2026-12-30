//! CSS shorthand expansion helpers.

use crate::{
    CssColor, CssError, Declaration, SourceLoc,
    color::parse_color,
    properties::{PropertyId, PropertyValue},
    properties_parse::parse_longhand_value,
    value::{Dimension, Length, parse_dimension, split_terms},
};

pub fn expand_shorthand(
    lower: &str,
    raw: &str,
    important: bool,
    loc: &SourceLoc,
) -> Result<Option<Vec<Declaration>>, CssError> {
    let result = match lower {
        "margin" => expand_box_dims(
            raw,
            important,
            loc,
            [
                PropertyId::MarginTop,
                PropertyId::MarginRight,
                PropertyId::MarginBottom,
                PropertyId::MarginLeft,
            ],
        )?,
        "padding" => expand_box_dims(
            raw,
            important,
            loc,
            [
                PropertyId::PaddingTop,
                PropertyId::PaddingRight,
                PropertyId::PaddingBottom,
                PropertyId::PaddingLeft,
            ],
        )?,
        "inset" => expand_box_dims(
            raw,
            important,
            loc,
            [
                PropertyId::Top,
                PropertyId::Right,
                PropertyId::Bottom,
                PropertyId::Left,
            ],
        )?,
        "border-width" => expand_box_dims(
            raw,
            important,
            loc,
            [
                PropertyId::BorderTopWidth,
                PropertyId::BorderRightWidth,
                PropertyId::BorderBottomWidth,
                PropertyId::BorderLeftWidth,
            ],
        )?,
        "border-radius" => expand_box_dims(
            raw,
            important,
            loc,
            [
                PropertyId::BorderTopLeftRadius,
                PropertyId::BorderTopRightRadius,
                PropertyId::BorderBottomRightRadius,
                PropertyId::BorderBottomLeftRadius,
            ],
        )?,
        "border-color" => expand_box_dims(
            raw,
            important,
            loc,
            [
                PropertyId::BorderTopColor,
                PropertyId::BorderRightColor,
                PropertyId::BorderBottomColor,
                PropertyId::BorderLeftColor,
            ],
        )?,
        "border" => expand_border_shorthand(raw, important, loc, None)?,
        "border-top" => expand_border_shorthand(raw, important, loc, Some(0))?,
        "border-right" => expand_border_shorthand(raw, important, loc, Some(1))?,
        "border-bottom" => expand_border_shorthand(raw, important, loc, Some(2))?,
        "border-left" => expand_border_shorthand(raw, important, loc, Some(3))?,
        "border-style" => expand_border_style(raw, important, loc)?,
        "gap" => expand_pair(
            raw,
            important,
            loc,
            PropertyId::RowGap,
            PropertyId::ColumnGap,
        )?,
        "overflow" => expand_pair(
            raw,
            important,
            loc,
            PropertyId::OverflowX,
            PropertyId::OverflowY,
        )?,
        "flex" => expand_flex(raw, important, loc)?,
        "background" => expand_background(raw, important, loc)?,
        "outline" => expand_outline(raw, important, loc)?,
        _ => return Ok(None),
    };
    Ok(Some(result))
}

fn expand_four_sides<'a>(raw: &'a str, loc: &SourceLoc) -> Result<[&'a str; 4], CssError> {
    let terms = split_terms(raw);
    match terms.len() {
        1 => Ok([terms[0], terms[0], terms[0], terms[0]]),
        2 => Ok([terms[0], terms[1], terms[0], terms[1]]),
        3 => Ok([terms[0], terms[1], terms[2], terms[1]]),
        4 => Ok([terms[0], terms[1], terms[2], terms[3]]),
        _ => Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("expected 1-4 values, got '{raw}'"),
        )),
    }
}

fn expand_box_dims(
    raw: &str,
    important: bool,
    loc: &SourceLoc,
    props: [PropertyId; 4],
) -> Result<Vec<Declaration>, CssError> {
    let expanded = expand_four_sides(raw, loc)?;
    props
        .into_iter()
        .zip(expanded)
        .map(|(prop, term)| {
            Ok(Declaration {
                value: parse_longhand_value(&prop, term, loc)?,
                property: prop,
                raw_value: term.to_owned(),
                important,
                loc: loc.clone(),
            })
        })
        .collect()
}

fn expand_pair(
    raw: &str,
    important: bool,
    loc: &SourceLoc,
    first: PropertyId,
    second: PropertyId,
) -> Result<Vec<Declaration>, CssError> {
    let terms = split_terms(raw);
    let (a, b) = match terms.len() {
        1 => (terms[0], terms[0]),
        2 => (terms[0], terms[1]),
        _ => {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("expected 1 or 2 values, got '{raw}'"),
            ));
        }
    };
    Ok(vec![
        Declaration {
            value: parse_longhand_value(&first, a, loc)?,
            property: first,
            raw_value: a.to_owned(),
            important,
            loc: loc.clone(),
        },
        Declaration {
            value: parse_longhand_value(&second, b, loc)?,
            property: second,
            raw_value: b.to_owned(),
            important,
            loc: loc.clone(),
        },
    ])
}

fn expand_border_style(
    raw: &str,
    important: bool,
    loc: &SourceLoc,
) -> Result<Vec<Declaration>, CssError> {
    let sides = expand_four_sides(raw, loc)?;
    let widths = [
        PropertyId::BorderTopWidth,
        PropertyId::BorderRightWidth,
        PropertyId::BorderBottomWidth,
        PropertyId::BorderLeftWidth,
    ];
    let mut out = Vec::new();
    for (t, width_prop) in sides.into_iter().zip(widths) {
        match t.to_ascii_lowercase().as_str() {
            "solid" => {}
            "none" => {
                out.push(Declaration {
                    property: width_prop,
                    raw_value: "0".into(),
                    value: PropertyValue::Dimension(Dimension::Length(Length::ZERO)),
                    important,
                    loc: loc.clone(),
                });
            }
            _ => {
                return Err(CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("unsupported border-style '{t}' (only solid|none)"),
                ));
            }
        }
    }
    Ok(out)
}

fn expand_border_shorthand(
    raw: &str,
    important: bool,
    loc: &SourceLoc,
    side: Option<usize>,
) -> Result<Vec<Declaration>, CssError> {
    let widths = [
        PropertyId::BorderTopWidth,
        PropertyId::BorderRightWidth,
        PropertyId::BorderBottomWidth,
        PropertyId::BorderLeftWidth,
    ];
    let colors = [
        PropertyId::BorderTopColor,
        PropertyId::BorderRightColor,
        PropertyId::BorderBottomColor,
        PropertyId::BorderLeftColor,
    ];
    let sides: Vec<usize> = match side {
        Some(i) => vec![i],
        None => vec![0, 1, 2, 3],
    };
    if raw.eq_ignore_ascii_case("none") {
        let mut out = Vec::new();
        for s in sides {
            out.push(Declaration {
                property: widths[s].clone(),
                raw_value: "0".into(),
                value: PropertyValue::Dimension(Dimension::Length(Length::ZERO)),
                important,
                loc: loc.clone(),
            });
            out.push(Declaration {
                property: colors[s].clone(),
                raw_value: "transparent".into(),
                value: PropertyValue::Color(CssColor::TRANSPARENT),
                important,
                loc: loc.clone(),
            });
        }
        return Ok(out);
    }
    let mut width_term: Option<&str> = None;
    let mut color_term: Option<&str> = None;
    let mut style_none = false;
    for term in split_terms(raw) {
        let lower = term.to_ascii_lowercase();
        if lower == "solid" {
            continue;
        }
        if lower == "none" {
            style_none = true;
            continue;
        }
        if width_term.is_none() && parse_dimension(term, loc).is_ok() {
            width_term = Some(term);
        } else if color_term.is_none()
            && (crate::value::contains_var_call(term) || parse_color(term, loc).is_ok())
        {
            color_term = Some(term);
        } else {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("invalid border shorthand term '{term}'"),
            ));
        }
    }
    let mut out = Vec::new();
    let mut push = |prop: &PropertyId, raw_val: &str| -> Result<(), CssError> {
        out.push(Declaration {
            value: parse_longhand_value(prop, raw_val, loc)?,
            property: prop.clone(),
            raw_value: raw_val.to_owned(),
            important,
            loc: loc.clone(),
        });
        Ok(())
    };
    for s in sides {
        if style_none {
            push(&widths[s], "0")?;
        } else if let Some(w) = width_term {
            push(&widths[s], w)?;
        }
        if let Some(c) = color_term {
            push(&colors[s], c)?;
        }
    }
    Ok(out)
}

fn expand_flex(raw: &str, important: bool, loc: &SourceLoc) -> Result<Vec<Declaration>, CssError> {
    let lower = raw.to_ascii_lowercase();
    let (grow, shrink, basis) = if lower == "none" {
        ("0", "0", "auto")
    } else if lower == "auto" {
        ("1", "1", "auto")
    } else {
        let terms = split_terms(raw);
        match terms.len() {
            1 => (terms[0], "1", "0px"),
            2 => (terms[0], terms[1], "0px"),
            3 => (terms[0], terms[1], terms[2]),
            _ => {
                return Err(CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("invalid flex shorthand '{raw}'"),
                ));
            }
        }
    };
    Ok(vec![
        Declaration {
            value: parse_longhand_value(&PropertyId::FlexGrow, grow, loc)?,
            property: PropertyId::FlexGrow,
            raw_value: grow.to_owned(),
            important,
            loc: loc.clone(),
        },
        Declaration {
            value: parse_longhand_value(&PropertyId::FlexShrink, shrink, loc)?,
            property: PropertyId::FlexShrink,
            raw_value: shrink.to_owned(),
            important,
            loc: loc.clone(),
        },
        Declaration {
            value: parse_longhand_value(&PropertyId::FlexBasis, basis, loc)?,
            property: PropertyId::FlexBasis,
            raw_value: basis.to_owned(),
            important,
            loc: loc.clone(),
        },
    ])
}

fn expand_background(
    raw: &str,
    important: bool,
    loc: &SourceLoc,
) -> Result<Vec<Declaration>, CssError> {
    let lower = raw.to_ascii_lowercase();
    let prop = if lower.starts_with("linear-gradient(") || lower.starts_with("url(") {
        PropertyId::BackgroundImage
    } else {
        PropertyId::BackgroundColor
    };
    Ok(vec![Declaration {
        value: parse_longhand_value(&prop, raw, loc)?,
        property: prop,
        raw_value: raw.to_owned(),
        important,
        loc: loc.clone(),
    }])
}

fn expand_outline(
    raw: &str,
    important: bool,
    loc: &SourceLoc,
) -> Result<Vec<Declaration>, CssError> {
    if raw.eq_ignore_ascii_case("none") {
        return Ok(vec![Declaration {
            property: PropertyId::OutlineWidth,
            raw_value: "0".into(),
            value: PropertyValue::Dimension(Dimension::Length(Length::ZERO)),
            important,
            loc: loc.clone(),
        }]);
    }
    let mut out = Vec::new();
    for term in split_terms(raw) {
        if matches!(term.to_ascii_lowercase().as_str(), "solid" | "none") {
            continue;
        }
        let prop = if parse_dimension(term, loc).is_ok() {
            PropertyId::OutlineWidth
        } else {
            PropertyId::OutlineColor
        };
        out.push(Declaration {
            value: parse_longhand_value(&prop, term, loc)?,
            property: prop,
            raw_value: term.to_owned(),
            important,
            loc: loc.clone(),
        });
    }
    Ok(out)
}
