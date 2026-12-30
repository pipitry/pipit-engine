//! DevTools [`StyleTrace`] assembly and computed property formatting.

use crate::{
    computed::{ComputedStyle, PropertyTrace, RuleMatchInfo, StyleTrace},
    value::{CalcExpr, Dimension, Length, LengthUnit, TransformOp},
};
use std::collections::BTreeMap;

pub(crate) fn build_trace(
    style: &ComputedStyle,
    parent_trace: Option<&StyleTrace>,
    trace_map: BTreeMap<String, Vec<RuleMatchInfo>>,
) -> StyleTrace {
    let mut properties = BTreeMap::new();
    for (name, mut chain) in trace_map {
        let winner = chain.pop();
        let overridden = chain.into_iter().rev().collect();
        let final_value = format_computed_property(style, &name)
            .or_else(|| winner.as_ref().map(|w| w.raw_value.clone()))
            .unwrap_or_default();
        properties.insert(
            name.clone(),
            PropertyTrace {
                property: name,
                final_value,
                inherited: false,
                winner,
                overridden,
            },
        );
    }

    const INHERITED_KEYS: &[&str] = &[
        "color",
        "font-family",
        "font-size",
        "font-weight",
        "line-height",
        "letter-spacing",
        "text-align",
        "white-space",
        "word-break",
        "visibility",
        "pointer-events",
        "cursor",
    ];
    for &key in INHERITED_KEYS {
        if !properties.contains_key(key)
            && let Some(val) = format_computed_property(style, key)
        {
            let ancestor_winner = parent_trace
                .and_then(|pt| pt.properties.get(key))
                .and_then(|entry| entry.winner.clone());
            properties.insert(
                key.to_owned(),
                PropertyTrace {
                    property: key.to_owned(),
                    final_value: val,
                    inherited: true,
                    winner: ancestor_winner,
                    overridden: Vec::new(),
                },
            );
        }
    }

    // Preserve inherited custom properties provenance from ancestors.
    for (var_name, val) in &style.custom_vars {
        if !properties.contains_key(var_name) {
            let ancestor_winner = parent_trace
                .and_then(|pt| pt.properties.get(var_name))
                .and_then(|entry| entry.winner.clone());
            properties.insert(
                var_name.clone(),
                PropertyTrace {
                    property: var_name.clone(),
                    final_value: val.clone(),
                    inherited: true,
                    winner: ancestor_winner,
                    overridden: Vec::new(),
                },
            );
        }
    }

    // Always expose core non-inherited properties when absent.
    for key in ["display", "opacity"] {
        if !properties.contains_key(key)
            && let Some(val) = format_computed_property(style, key)
        {
            properties.insert(
                key.to_owned(),
                PropertyTrace {
                    property: key.to_owned(),
                    final_value: val,
                    inherited: false,
                    winner: None,
                    overridden: Vec::new(),
                },
            );
        }
    }
    StyleTrace { properties }
}

pub fn format_computed_property(style: &ComputedStyle, name: &str) -> Option<String> {
    Some(match name {
        "display" => format!("{:?}", style.display).to_ascii_lowercase(),
        "position" => format!("{:?}", style.position).to_ascii_lowercase(),
        "box-sizing" => format!("{:?}", style.box_sizing).to_ascii_lowercase(),
        "top" => format_dimension(&style.top),
        "right" => format_dimension(&style.right),
        "bottom" => format_dimension(&style.bottom),
        "left" => format_dimension(&style.left),
        "width" => format_dimension(&style.width),
        "height" => format_dimension(&style.height),
        "min-width" => format_dimension(&style.min_width),
        "min-height" => format_dimension(&style.min_height),
        "max-width" => format_dimension(&style.max_width),
        "max-height" => format_dimension(&style.max_height),
        "aspect-ratio" => style
            .aspect_ratio
            .map_or_else(|| "auto".to_owned(), |v| format!("{v:.3}")),
        "margin-top" => format_dimension(&style.margin[0]),
        "margin-right" => format_dimension(&style.margin[1]),
        "margin-bottom" => format_dimension(&style.margin[2]),
        "margin-left" => format_dimension(&style.margin[3]),
        "padding-top" => format_dimension(&style.padding[0]),
        "padding-right" => format_dimension(&style.padding[1]),
        "padding-bottom" => format_dimension(&style.padding[2]),
        "padding-left" => format_dimension(&style.padding[3]),
        "row-gap" => format_dimension(&style.row_gap),
        "column-gap" => format_dimension(&style.column_gap),
        "flex-direction" => format!("{:?}", style.flex_direction).to_ascii_lowercase(),
        "flex-wrap" => format!("{:?}", style.flex_wrap).to_ascii_lowercase(),
        "flex-grow" => format!("{}", style.flex_grow),
        "flex-shrink" => format!("{}", style.flex_shrink),
        "flex-basis" => format_dimension(&style.flex_basis),
        "align-items" => format!("{:?}", style.align_items).to_ascii_lowercase(),
        "align-self" => format!("{:?}", style.align_self).to_ascii_lowercase(),
        "align-content" => format!("{:?}", style.align_content).to_ascii_lowercase(),
        "justify-content" => format!("{:?}", style.justify_content).to_ascii_lowercase(),
        "justify-items" => format!("{:?}", style.justify_items).to_ascii_lowercase(),
        "justify-self" => format!("{:?}", style.justify_self).to_ascii_lowercase(),
        "overflow-x" => format!("{:?}", style.overflow.x).to_ascii_lowercase(),
        "overflow-y" => format!("{:?}", style.overflow.y).to_ascii_lowercase(),
        "z-index" => style.z_index.to_string(),
        "background-color" => style.background_color.to_css_string(),
        "border-top-width" => format!("{:.2}px", style.border.top_width),
        "border-right-width" => format!("{:.2}px", style.border.right_width),
        "border-bottom-width" => format!("{:.2}px", style.border.bottom_width),
        "border-left-width" => format!("{:.2}px", style.border.left_width),
        "border-top-color" => style.border.top_color.to_css_string(),
        "border-right-color" => style.border.right_color.to_css_string(),
        "border-bottom-color" => style.border.bottom_color.to_css_string(),
        "border-left-color" => style.border.left_color.to_css_string(),
        "border-top-left-radius" => format_dimension(&style.border_radius_dims[0]),
        "border-top-right-radius" => format_dimension(&style.border_radius_dims[1]),
        "border-bottom-right-radius" => format_dimension(&style.border_radius_dims[2]),
        "border-bottom-left-radius" => format_dimension(&style.border_radius_dims[3]),
        "outline-width" => format!("{:.2}px", style.outline_width),
        "outline-color" => style.outline_color.to_css_string(),
        "outline-offset" => format!("{:.2}px", style.outline_offset),
        "opacity" => format!("{:.3}", style.opacity),
        "visibility" => format!("{:?}", style.visibility).to_ascii_lowercase(),
        "pointer-events" => format!("{:?}", style.pointer_events).to_ascii_lowercase(),
        "cursor" => format!("{:?}", style.cursor).to_ascii_lowercase(),
        "font-family" => style.font_family.clone(),
        "font-size" => format!("{:.2}px", style.font_size),
        "font-weight" => style.font_weight.to_string(),
        "line-height" => style
            .line_height
            .map_or_else(|| "normal".to_owned(), |v| format!("{v:.2}px")),
        "letter-spacing" => format!("{:.2}px", style.letter_spacing),
        "color" => style.color.to_css_string(),
        "text-align" => format!("{:?}", style.text_align).to_ascii_lowercase(),
        "white-space" => format!("{:?}", style.white_space).to_ascii_lowercase(),
        "word-break" => format!("{:?}", style.word_break).to_ascii_lowercase(),
        "text-overflow" => format!("{:?}", style.text_overflow).to_ascii_lowercase(),
        "transform-origin" => format!(
            "{} {}",
            format_dimension(&style.transform_origin[0]),
            format_dimension(&style.transform_origin[1])
        ),
        "transform" => format_transform(style),
        "border-image-source" => style
            .border_image_source
            .as_ref()
            .map_or_else(|| "none".to_owned(), |src| format!("url(\"{src}\")")),
        "border-image-slice" => style.nine_slice.map_or_else(
            || "none".to_owned(),
            |ns| {
                if ns.fill {
                    format!("{} {} {} {} fill", ns.top, ns.right, ns.bottom, ns.left)
                } else {
                    format!("{} {} {} {}", ns.top, ns.right, ns.bottom, ns.left)
                }
            },
        ),
        other => style.custom_vars.get(other)?.clone(),
    })
}

fn format_transform(style: &ComputedStyle) -> String {
    if style.transform_animated {
        return format!(
            "translate({:.2}px, {:.2}px) rotate({:.2}deg) scale({:.2}, {:.2})",
            style.transform.translate_x,
            style.transform.translate_y,
            style.transform.rotate_deg,
            style.transform.scale_x,
            style.transform.scale_y,
        );
    }
    if style.transform_ops.is_empty() {
        return "none".to_owned();
    }
    style
        .transform_ops
        .iter()
        .map(|op| match op {
            TransformOp::Translate(x, y) => {
                format!(
                    "translate({}, {})",
                    format_dimension(x),
                    format_dimension(y)
                )
            }
            TransformOp::TranslateX(x) => format!("translateX({})", format_dimension(x)),
            TransformOp::TranslateY(y) => format!("translateY({})", format_dimension(y)),
            TransformOp::Scale(sx, sy) => format!("scale({sx}, {sy})"),
            TransformOp::ScaleX(sx) => format!("scaleX({sx})"),
            TransformOp::ScaleY(sy) => format!("scaleY({sy})"),
            TransformOp::RotateDeg(deg) => format!("rotate({deg}deg)"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_dimension(dim: &Dimension) -> String {
    match dim {
        Dimension::Auto => "auto".to_owned(),
        Dimension::Length(l) => format_length(*l),
        Dimension::Calc(expr) => format!("calc({})", format_calc(expr)),
    }
}

fn format_length(l: Length) -> String {
    let unit = match l.unit {
        LengthUnit::Px => "px",
        LengthUnit::Percent => "%",
        LengthUnit::Vw => "vw",
        LengthUnit::Vh => "vh",
        LengthUnit::VMin => "vmin",
        LengthUnit::VMax => "vmax",
        LengthUnit::Rem => "rem",
        LengthUnit::Fr => "fr",
    };
    format!("{}{unit}", l.value)
}

fn format_calc(expr: &CalcExpr) -> String {
    match expr {
        CalcExpr::Length(l) => format_length(*l),
        CalcExpr::Number(n) => format!("{n}"),
        CalcExpr::Env(inset, fb) => {
            let name = match inset {
                crate::SafeAreaInset::Top => "safe-area-inset-top",
                crate::SafeAreaInset::Right => "safe-area-inset-right",
                crate::SafeAreaInset::Bottom => "safe-area-inset-bottom",
                crate::SafeAreaInset::Left => "safe-area-inset-left",
            };
            match fb {
                Some(f) => format!("env({name}, {})", format_calc(f)),
                None => format!("env({name})"),
            }
        }
        CalcExpr::Add(a, b) => format!("({} + {})", format_calc(a), format_calc(b)),
        CalcExpr::Sub(a, b) => format!("({} - {})", format_calc(a), format_calc(b)),
        CalcExpr::Mul(a, b) => format!("({} * {})", format_calc(a), format_calc(b)),
        CalcExpr::Div(a, b) => format!("({} / {})", format_calc(a), format_calc(b)),
        CalcExpr::Min(items) => format!(
            "min({})",
            items.iter().map(format_calc).collect::<Vec<_>>().join(", ")
        ),
        CalcExpr::Max(items) => format!(
            "max({})",
            items.iter().map(format_calc).collect::<Vec<_>>().join(", ")
        ),
        CalcExpr::Clamp(a, b, c) => format!(
            "clamp({}, {}, {})",
            format_calc(a),
            format_calc(b),
            format_calc(c)
        ),
    }
}
