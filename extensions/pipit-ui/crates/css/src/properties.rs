//! Strict Game CSS property whitelist and extensible game property plugins.

use crate::{
    CssColor, CssError, Declaration, SourceLoc,
    properties_parse::{expand_shorthand, parse_longhand_value},
    value::{
        AlignContent, AlignItems, AlignSelf, AnimationSpec, BoxShadowSpec, BoxSizing, CursorKind,
        DesignCanvas, Dimension, Display, FlexDirection, FlexWrap, GridAutoFlow, GridPlacement,
        GridTrack, ImageRect, JustifyContent, LinearGradient, NineSlice, Overflow, PointerEvents,
        Position, TextAlign, TextOverflow, TextShadowSpec, TransformOp, TransitionSpec, Visibility,
        WhiteSpace, WordBreak, split_terms,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PropertyId {
    Display,
    Position,
    BoxSizing,
    Top,
    Right,
    Bottom,
    Left,
    Width,
    Height,
    MinWidth,
    MinHeight,
    MaxWidth,
    MaxHeight,
    AspectRatio,
    MarginTop,
    MarginRight,
    MarginBottom,
    MarginLeft,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    RowGap,
    ColumnGap,
    FlexDirection,
    FlexWrap,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    AlignItems,
    AlignSelf,
    AlignContent,
    JustifyContent,
    JustifyItems,
    JustifySelf,
    GridTemplateColumns,
    GridTemplateRows,
    GridAutoFlow,
    GridAutoColumns,
    GridAutoRows,
    GridColumn,
    GridRow,
    OverflowX,
    OverflowY,
    ZIndex,
    BackgroundColor,
    BackgroundImage,
    BorderTopWidth,
    BorderRightWidth,
    BorderBottomWidth,
    BorderLeftWidth,
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    BorderTopLeftRadius,
    BorderTopRightRadius,
    BorderBottomRightRadius,
    BorderBottomLeftRadius,
    OutlineWidth,
    OutlineColor,
    OutlineOffset,
    BoxShadow,
    Opacity,
    Visibility,
    Transform,
    TransformOrigin,
    PointerEvents,
    Cursor,
    FontFamily,
    FontSize,
    FontWeight,
    LineHeight,
    LetterSpacing,
    Color,
    TextAlign,
    WhiteSpace,
    WordBreak,
    TextOverflow,
    TextShadow,
    Transition,
    Animation,
    BorderImageSource,
    BorderImageSlice,
    Custom(String),
}

impl PropertyId {
    pub fn as_css_name(&self) -> &str {
        match self {
            Self::Display => "display",
            Self::Position => "position",
            Self::BoxSizing => "box-sizing",
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Width => "width",
            Self::Height => "height",
            Self::MinWidth => "min-width",
            Self::MinHeight => "min-height",
            Self::MaxWidth => "max-width",
            Self::MaxHeight => "max-height",
            Self::AspectRatio => "aspect-ratio",
            Self::MarginTop => "margin-top",
            Self::MarginRight => "margin-right",
            Self::MarginBottom => "margin-bottom",
            Self::MarginLeft => "margin-left",
            Self::PaddingTop => "padding-top",
            Self::PaddingRight => "padding-right",
            Self::PaddingBottom => "padding-bottom",
            Self::PaddingLeft => "padding-left",
            Self::RowGap => "row-gap",
            Self::ColumnGap => "column-gap",
            Self::FlexDirection => "flex-direction",
            Self::FlexWrap => "flex-wrap",
            Self::FlexGrow => "flex-grow",
            Self::FlexShrink => "flex-shrink",
            Self::FlexBasis => "flex-basis",
            Self::AlignItems => "align-items",
            Self::AlignSelf => "align-self",
            Self::AlignContent => "align-content",
            Self::JustifyContent => "justify-content",
            Self::JustifyItems => "justify-items",
            Self::JustifySelf => "justify-self",
            Self::GridTemplateColumns => "grid-template-columns",
            Self::GridTemplateRows => "grid-template-rows",
            Self::GridAutoFlow => "grid-auto-flow",
            Self::GridAutoColumns => "grid-auto-columns",
            Self::GridAutoRows => "grid-auto-rows",
            Self::GridColumn => "grid-column",
            Self::GridRow => "grid-row",
            Self::OverflowX => "overflow-x",
            Self::OverflowY => "overflow-y",
            Self::ZIndex => "z-index",
            Self::BackgroundColor => "background-color",
            Self::BackgroundImage => "background-image",
            Self::BorderTopWidth => "border-top-width",
            Self::BorderRightWidth => "border-right-width",
            Self::BorderBottomWidth => "border-bottom-width",
            Self::BorderLeftWidth => "border-left-width",
            Self::BorderTopColor => "border-top-color",
            Self::BorderRightColor => "border-right-color",
            Self::BorderBottomColor => "border-bottom-color",
            Self::BorderLeftColor => "border-left-color",
            Self::BorderTopLeftRadius => "border-top-left-radius",
            Self::BorderTopRightRadius => "border-top-right-radius",
            Self::BorderBottomRightRadius => "border-bottom-right-radius",
            Self::BorderBottomLeftRadius => "border-bottom-left-radius",
            Self::OutlineWidth => "outline-width",
            Self::OutlineColor => "outline-color",
            Self::OutlineOffset => "outline-offset",
            Self::BoxShadow => "box-shadow",
            Self::Opacity => "opacity",
            Self::Visibility => "visibility",
            Self::Transform => "transform",
            Self::TransformOrigin => "transform-origin",
            Self::PointerEvents => "pointer-events",
            Self::Cursor => "cursor",
            Self::FontFamily => "font-family",
            Self::FontSize => "font-size",
            Self::FontWeight => "font-weight",
            Self::LineHeight => "line-height",
            Self::LetterSpacing => "letter-spacing",
            Self::Color => "color",
            Self::TextAlign => "text-align",
            Self::WhiteSpace => "white-space",
            Self::WordBreak => "word-break",
            Self::TextOverflow => "text-overflow",
            Self::TextShadow => "text-shadow",
            Self::Transition => "transition",
            Self::Animation => "animation",
            Self::BorderImageSource => "border-image-source",
            Self::BorderImageSlice => "border-image-slice",
            Self::Custom(name) => name.as_str(),
        }
    }
}

pub fn is_inherited_property(id: &PropertyId) -> bool {
    matches!(
        id,
        PropertyId::Color
            | PropertyId::FontFamily
            | PropertyId::FontSize
            | PropertyId::FontWeight
            | PropertyId::LineHeight
            | PropertyId::LetterSpacing
            | PropertyId::TextAlign
            | PropertyId::WhiteSpace
            | PropertyId::WordBreak
            | PropertyId::TextShadow
            | PropertyId::Visibility
            | PropertyId::PointerEvents
            | PropertyId::Cursor
            | PropertyId::Custom(_)
    )
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PropertyValue {
    VarRef(String),
    Display(Display),
    Position(Position),
    BoxSizing(BoxSizing),
    Dimension(Dimension),
    Number(f32),
    Integer(i32),
    FlexDirection(FlexDirection),
    FlexWrap(FlexWrap),
    AlignItems(AlignItems),
    AlignSelf(AlignSelf),
    AlignContent(AlignContent),
    JustifyContent(JustifyContent),
    GridTracks(Vec<GridTrack>),
    GridAutoFlow(GridAutoFlow),
    GridPlacement(GridPlacement),
    Overflow(Overflow),
    Color(CssColor),
    BackgroundImage(BackgroundImageValue),
    BoxShadows(Vec<BoxShadowSpec>),
    Visibility(Visibility),
    Transform(Vec<TransformOp>),
    TransformOrigin(Dimension, Dimension),
    PointerEvents(PointerEvents),
    Cursor(CursorKind),
    String(String),
    FontWeight(u16),
    TextAlign(TextAlign),
    WhiteSpace(WhiteSpace),
    WordBreak(WordBreak),
    TextOverflow(TextOverflow),
    TextShadow(Option<TextShadowSpec>),
    Transitions(Vec<TransitionSpec>),
    Animations(Vec<AnimationSpec>),
    DesignCanvas(DesignCanvas),
    BorderImageSource(Option<String>),
    NineSlice(NineSlice),
    ImageRect(ImageRect),
    ImageTint(CssColor),
    CustomRaw(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BackgroundImageValue {
    None,
    Url(String),
    LinearGradient(LinearGradient),
}

/// Plugin hook for validating custom game CSS properties.
pub trait CustomPropertyPlugin: Send + Sync {
    fn property_name(&self) -> &str;
    fn parse(&self, raw: &str, loc: &SourceLoc) -> Result<PropertyValue, CssError>;
}

/// Registry of custom game extension property validators.
#[derive(Clone, Default)]
pub struct PropertyRegistry {
    plugins: HashMap<String, Arc<dyn CustomPropertyPlugin>>,
}

impl PropertyRegistry {
    pub fn with_builtins() -> Self {
        let mut reg = Self::default();
        reg.register(Arc::new(DesignCanvasPlugin));
        reg.register(Arc::new(ImageRectPlugin));
        reg.register(Arc::new(ImageTintPlugin));
        reg
    }

    pub fn register(&mut self, plugin: Arc<dyn CustomPropertyPlugin>) {
        self.plugins
            .insert(plugin.property_name().to_owned(), plugin);
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn CustomPropertyPlugin>> {
        self.plugins.get(name)
    }
}

pub(crate) fn parse_px_values(
    raw: &str,
    label: &str,
    loc: &SourceLoc,
) -> Result<Vec<f32>, CssError> {
    split_terms(raw)
        .into_iter()
        .map(|term| {
            crate::value::parse_finite_f32(term.strip_suffix("px").unwrap_or(term)).ok_or_else(
                || {
                    CssError::new(
                        loc.file.clone(),
                        loc.line,
                        loc.col,
                        format!("invalid {label} value '{term}'"),
                    )
                },
            )
        })
        .collect()
}

fn parse_fixed_px_values<const N: usize>(
    raw: &str,
    label: &str,
    usage: &str,
    loc: &SourceLoc,
) -> Result<[f32; N], CssError> {
    let vals = parse_px_values(raw, label, loc)?;
    vals.try_into().map_err(|_| {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("{label} expects '{usage}'"),
        )
    })
}

struct DesignCanvasPlugin;
impl CustomPropertyPlugin for DesignCanvasPlugin {
    fn property_name(&self) -> &str {
        "--pipit-design-canvas"
    }

    fn parse(&self, raw: &str, loc: &SourceLoc) -> Result<PropertyValue, CssError> {
        let [width, height] =
            parse_fixed_px_values::<2>(raw, "--pipit-design-canvas", "<width> <height>", loc)?;
        if width <= 0.0 || height <= 0.0 {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("--pipit-design-canvas dimensions must be positive: '{raw}'"),
            ));
        }
        Ok(PropertyValue::DesignCanvas(DesignCanvas { width, height }))
    }
}

struct ImageRectPlugin;
impl CustomPropertyPlugin for ImageRectPlugin {
    fn property_name(&self) -> &str {
        "--pipit-image-rect"
    }

    fn parse(&self, raw: &str, loc: &SourceLoc) -> Result<PropertyValue, CssError> {
        let [x, y, width, height] =
            parse_fixed_px_values::<4>(raw, "--pipit-image-rect", "<x> <y> <w> <h>", loc)?;
        if x < 0.0 || y < 0.0 || width <= 0.0 || height <= 0.0 {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!(
                    "--pipit-image-rect requires x >= 0, y >= 0, width > 0, height > 0: '{raw}'"
                ),
            ));
        }
        Ok(PropertyValue::ImageRect(ImageRect {
            x,
            y,
            width,
            height,
        }))
    }
}

struct ImageTintPlugin;
impl CustomPropertyPlugin for ImageTintPlugin {
    fn property_name(&self) -> &str {
        "--pipit-image-tint"
    }

    fn parse(&self, raw: &str, loc: &SourceLoc) -> Result<PropertyValue, CssError> {
        Ok(PropertyValue::ImageTint(crate::color::parse_color(
            raw, loc,
        )?))
    }
}

/// Validate a CSS property name and raw value against the strict Game CSS whitelist,
/// expanding shorthands into one or more [`Declaration`]s.
pub fn parse_declaration(
    name: &str,
    raw_value: &str,
    important: bool,
    loc: &SourceLoc,
    registry: &PropertyRegistry,
) -> Result<Vec<Declaration>, CssError> {
    let raw = raw_value.trim();
    if crate::value::contains_var_call(raw) {
        crate::value::validate_var_syntax(raw, loc)?;
    }
    if name.starts_with("--") {
        let value = if let Some(plugin) = registry.get(name) {
            if crate::value::contains_var_call(raw) {
                PropertyValue::VarRef(raw.to_owned())
            } else {
                plugin.parse(raw, loc)?
            }
        } else {
            PropertyValue::CustomRaw(raw.to_owned())
        };
        return Ok(vec![Declaration {
            property: PropertyId::Custom(name.to_owned()),
            raw_value: raw.to_owned(),
            value,
            important,
            loc: loc.clone(),
        }]);
    }

    let lower = name.to_ascii_lowercase();
    if raw.is_empty() {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("missing value for property '{name}'"),
        ));
    }
    if let Some(plugin) = registry.get(&lower) {
        let value = if crate::value::contains_var_call(raw) {
            PropertyValue::VarRef(raw.to_owned())
        } else {
            plugin.parse(raw, loc)?
        };
        return Ok(vec![Declaration {
            property: PropertyId::Custom(lower),
            raw_value: raw.to_owned(),
            value,
            important,
            loc: loc.clone(),
        }]);
    }

    if let Some(expanded) = expand_shorthand(&lower, raw, important, loc)? {
        return Ok(expanded);
    }

    let prop = lookup_longhand(&lower).ok_or_else(|| {
        CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("unsupported CSS property '{name}'"),
        )
    })?;
    let value = parse_longhand_value(&prop, raw, loc)?;
    Ok(vec![Declaration {
        property: prop,
        raw_value: raw.to_owned(),
        value,
        important,
        loc: loc.clone(),
    }])
}

pub fn lookup_longhand(name: &str) -> Option<PropertyId> {
    Some(match name {
        "display" => PropertyId::Display,
        "position" => PropertyId::Position,
        "box-sizing" => PropertyId::BoxSizing,
        "top" => PropertyId::Top,
        "right" => PropertyId::Right,
        "bottom" => PropertyId::Bottom,
        "left" => PropertyId::Left,
        "width" => PropertyId::Width,
        "height" => PropertyId::Height,
        "min-width" => PropertyId::MinWidth,
        "min-height" => PropertyId::MinHeight,
        "max-width" => PropertyId::MaxWidth,
        "max-height" => PropertyId::MaxHeight,
        "aspect-ratio" => PropertyId::AspectRatio,
        "margin-top" => PropertyId::MarginTop,
        "margin-right" => PropertyId::MarginRight,
        "margin-bottom" => PropertyId::MarginBottom,
        "margin-left" => PropertyId::MarginLeft,
        "padding-top" => PropertyId::PaddingTop,
        "padding-right" => PropertyId::PaddingRight,
        "padding-bottom" => PropertyId::PaddingBottom,
        "padding-left" => PropertyId::PaddingLeft,
        "row-gap" => PropertyId::RowGap,
        "column-gap" => PropertyId::ColumnGap,
        "flex-direction" => PropertyId::FlexDirection,
        "flex-wrap" => PropertyId::FlexWrap,
        "flex-grow" => PropertyId::FlexGrow,
        "flex-shrink" => PropertyId::FlexShrink,
        "flex-basis" => PropertyId::FlexBasis,
        "align-items" => PropertyId::AlignItems,
        "align-self" => PropertyId::AlignSelf,
        "align-content" => PropertyId::AlignContent,
        "justify-content" => PropertyId::JustifyContent,
        "justify-items" => PropertyId::JustifyItems,
        "justify-self" => PropertyId::JustifySelf,
        "grid-template-columns" => PropertyId::GridTemplateColumns,
        "grid-template-rows" => PropertyId::GridTemplateRows,
        "grid-auto-flow" => PropertyId::GridAutoFlow,
        "grid-auto-columns" => PropertyId::GridAutoColumns,
        "grid-auto-rows" => PropertyId::GridAutoRows,
        "grid-column" => PropertyId::GridColumn,
        "grid-row" => PropertyId::GridRow,
        "overflow-x" => PropertyId::OverflowX,
        "overflow-y" => PropertyId::OverflowY,
        "z-index" => PropertyId::ZIndex,
        "background-color" => PropertyId::BackgroundColor,
        "background-image" => PropertyId::BackgroundImage,
        "border-top-width" => PropertyId::BorderTopWidth,
        "border-right-width" => PropertyId::BorderRightWidth,
        "border-bottom-width" => PropertyId::BorderBottomWidth,
        "border-left-width" => PropertyId::BorderLeftWidth,
        "border-top-color" => PropertyId::BorderTopColor,
        "border-right-color" => PropertyId::BorderRightColor,
        "border-bottom-color" => PropertyId::BorderBottomColor,
        "border-left-color" => PropertyId::BorderLeftColor,
        "border-top-left-radius" => PropertyId::BorderTopLeftRadius,
        "border-top-right-radius" => PropertyId::BorderTopRightRadius,
        "border-bottom-right-radius" => PropertyId::BorderBottomRightRadius,
        "border-bottom-left-radius" => PropertyId::BorderBottomLeftRadius,
        "outline-width" => PropertyId::OutlineWidth,
        "outline-color" => PropertyId::OutlineColor,
        "outline-offset" => PropertyId::OutlineOffset,
        "box-shadow" => PropertyId::BoxShadow,
        "opacity" => PropertyId::Opacity,
        "visibility" => PropertyId::Visibility,
        "transform" => PropertyId::Transform,
        "transform-origin" => PropertyId::TransformOrigin,
        "pointer-events" => PropertyId::PointerEvents,
        "cursor" => PropertyId::Cursor,
        "font-family" => PropertyId::FontFamily,
        "font-size" => PropertyId::FontSize,
        "font-weight" => PropertyId::FontWeight,
        "line-height" => PropertyId::LineHeight,
        "letter-spacing" => PropertyId::LetterSpacing,
        "color" => PropertyId::Color,
        "text-align" => PropertyId::TextAlign,
        "white-space" => PropertyId::WhiteSpace,
        "word-break" => PropertyId::WordBreak,
        "text-overflow" => PropertyId::TextOverflow,
        "text-shadow" => PropertyId::TextShadow,
        "transition" => PropertyId::Transition,
        "animation" => PropertyId::Animation,
        "border-image-source" => PropertyId::BorderImageSource,
        "border-image-slice" => PropertyId::BorderImageSlice,
        _ => return None,
    })
}
