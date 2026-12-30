//! Resolved [`ComputedStyle`], dimension evaluation, interpolation, and DevTools [`StyleTrace`].

use crate::{
    CssColor, SourceLoc, Specificity,
    properties::BackgroundImageValue,
    value::{
        AlignContent, AlignItems, AlignSelf, AnimationSpec, BoxShadowSpec, BoxSizing, CalcExpr,
        CursorKind, DesignCanvas, Dimension, Display, FlexDirection, FlexWrap, GridAutoFlow,
        GridPlacement, GridTrack, ImageRect, JustifyContent, Length, LengthUnit, NineSlice,
        Overflow, PointerEvents, Position, SafeAreaInset, TextAlign, TextOverflow, TextShadowSpec,
        TransformOp, TransitionSpec, Visibility, WhiteSpace, WordBreak,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use crate::resolve::StyleResolver;

/// Viewport and safe-area parameters for evaluating CSS length/math expressions.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StyleContext {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub rem_px: f32,
    /// `[top, right, bottom, left]` in logical pixels.
    pub safe_area: [f32; 4],
}

impl Default for StyleContext {
    fn default() -> Self {
        Self {
            viewport_width: 1280.0,
            viewport_height: 720.0,
            rem_px: 16.0,
            safe_area: [0.0; 4],
        }
    }
}

impl StyleContext {
    pub fn resolve_length(&self, len: Length, percent_basis: f32) -> f32 {
        match len.unit {
            LengthUnit::Px => len.value,
            LengthUnit::Percent => percent_basis * (len.value / 100.0),
            LengthUnit::Vw => self.viewport_width * (len.value / 100.0),
            LengthUnit::Vh => self.viewport_height * (len.value / 100.0),
            LengthUnit::VMin => self.viewport_width.min(self.viewport_height) * (len.value / 100.0),
            LengthUnit::VMax => self.viewport_width.max(self.viewport_height) * (len.value / 100.0),
            LengthUnit::Rem => self.rem_px * len.value,
            LengthUnit::Fr => len.value,
        }
    }

    pub fn eval_calc(&self, expr: &CalcExpr, percent_basis: f32) -> f32 {
        let out = match expr {
            CalcExpr::Length(l) => self.resolve_length(*l, percent_basis),
            CalcExpr::Number(n) => *n,
            CalcExpr::Env(inset, fallback) => {
                let v = match inset {
                    SafeAreaInset::Top => self.safe_area[0],
                    SafeAreaInset::Right => self.safe_area[1],
                    SafeAreaInset::Bottom => self.safe_area[2],
                    SafeAreaInset::Left => self.safe_area[3],
                };
                if v > 0.0 {
                    v
                } else {
                    fallback
                        .as_deref()
                        .map_or(0.0, |fb| self.eval_calc(fb, percent_basis))
                }
            }
            CalcExpr::Add(a, b) => {
                self.eval_calc(a, percent_basis) + self.eval_calc(b, percent_basis)
            }
            CalcExpr::Sub(a, b) => {
                self.eval_calc(a, percent_basis) - self.eval_calc(b, percent_basis)
            }
            CalcExpr::Mul(a, b) => {
                self.eval_calc(a, percent_basis) * self.eval_calc(b, percent_basis)
            }
            CalcExpr::Div(a, b) => {
                let d = self.eval_calc(b, percent_basis);
                if d.abs() < 1e-6 || !d.is_finite() {
                    0.0
                } else {
                    self.eval_calc(a, percent_basis) / d
                }
            }
            CalcExpr::Min(items) => items
                .iter()
                .map(|e| self.eval_calc(e, percent_basis))
                .filter(|v| v.is_finite())
                .reduce(f32::min)
                .unwrap_or(0.0),
            CalcExpr::Max(items) => items
                .iter()
                .map(|e| self.eval_calc(e, percent_basis))
                .filter(|v| v.is_finite())
                .reduce(f32::max)
                .unwrap_or(0.0),
            CalcExpr::Clamp(lo, val, hi) => {
                let lo = self.eval_calc(lo, percent_basis);
                let v = self.eval_calc(val, percent_basis);
                let hi = self.eval_calc(hi, percent_basis);
                if !lo.is_finite() || !v.is_finite() || !hi.is_finite() {
                    0.0
                } else {
                    v.clamp(lo, hi.max(lo))
                }
            }
        };
        if out.is_finite() { out } else { 0.0 }
    }

    pub fn resolve_dimension_px(&self, dim: &Dimension, percent_basis: f32) -> Option<f32> {
        match dim {
            Dimension::Auto => None,
            Dimension::Length(l) => Some(self.resolve_length(*l, percent_basis)),
            Dimension::Calc(expr) => Some(self.eval_calc(expr, percent_basis)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComputedBorder {
    pub top_width: f32,
    pub right_width: f32,
    pub bottom_width: f32,
    pub left_width: f32,
    pub top_color: CssColor,
    pub right_color: CssColor,
    pub bottom_color: CssColor,
    pub left_color: CssColor,
    /// `[top_left, top_right, bottom_right, bottom_left]`
    pub radius: [f32; 4],
}

impl Default for ComputedBorder {
    fn default() -> Self {
        Self {
            top_width: 0.0,
            right_width: 0.0,
            bottom_width: 0.0,
            left_width: 0.0,
            top_color: CssColor::TRANSPARENT,
            right_color: CssColor::TRANSPARENT,
            bottom_color: CssColor::TRANSPARENT,
            left_color: CssColor::TRANSPARENT,
            radius: [0.0; 4],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputedOverflow {
    pub x: Overflow,
    pub y: Overflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComputedBoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: CssColor,
    pub inset: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComputedTextShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub color: CssColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComputedTransform {
    pub translate_x: f32,
    pub translate_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotate_deg: f32,
    /// Normalized `[0..1]` origin inside the element box (default `0.5, 0.5`).
    pub origin_x: f32,
    pub origin_y: f32,
}

impl Default for ComputedTransform {
    fn default() -> Self {
        Self {
            translate_x: 0.0,
            translate_y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotate_deg: 0.0,
            origin_x: 0.5,
            origin_y: 0.5,
        }
    }
}

impl ComputedTransform {
    pub fn is_identity(&self) -> bool {
        self.translate_x.abs() < 1e-4
            && self.translate_y.abs() < 1e-4
            && (self.scale_x - 1.0).abs() < 1e-4
            && (self.scale_y - 1.0).abs() < 1e-4
            && self.rotate_deg.abs() < 1e-4
    }
}

pub type ComputedFontWeight = u16;

/// Full computed style for a single DOM node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComputedStyle {
    // Layout
    pub display: Display,
    pub position: Position,
    pub box_sizing: BoxSizing,
    pub top: Dimension,
    pub right: Dimension,
    pub bottom: Dimension,
    pub left: Dimension,
    pub width: Dimension,
    pub height: Dimension,
    pub min_width: Dimension,
    pub min_height: Dimension,
    pub max_width: Dimension,
    pub max_height: Dimension,
    pub aspect_ratio: Option<f32>,
    pub margin: [Dimension; 4],
    pub padding: [Dimension; 4],
    pub row_gap: Dimension,
    pub column_gap: Dimension,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Dimension,
    pub align_items: AlignItems,
    pub align_self: AlignSelf,
    pub align_content: AlignContent,
    pub justify_content: JustifyContent,
    pub justify_items: AlignItems,
    pub justify_self: AlignSelf,
    pub grid_template_columns: Vec<GridTrack>,
    pub grid_template_rows: Vec<GridTrack>,
    pub grid_auto_flow: GridAutoFlow,
    pub grid_auto_columns: Vec<GridTrack>,
    pub grid_auto_rows: Vec<GridTrack>,
    pub grid_column: GridPlacement,
    pub grid_row: GridPlacement,
    pub overflow: ComputedOverflow,
    pub z_index: i32,
    // Visual
    pub background_color: CssColor,
    pub background_image: BackgroundImageValue,
    pub border: ComputedBorder,
    pub border_radius_dims: [Dimension; 4],
    pub outline_width: f32,
    pub outline_color: CssColor,
    pub outline_offset: f32,
    pub box_shadows: Vec<ComputedBoxShadow>,
    pub opacity: f32,
    pub visibility: Visibility,
    pub transform_ops: Vec<TransformOp>,
    pub transform_origin: [Dimension; 2],
    pub transform: ComputedTransform,
    /// Set to `true` when an active transition or `@keyframes` animation drives `transform`.
    pub transform_animated: bool,
    pub pointer_events: PointerEvents,
    pub cursor: CursorKind,
    // Typography
    pub font_family: String,
    pub font_size: f32,
    pub font_weight: ComputedFontWeight,
    pub line_height: Option<f32>,
    pub letter_spacing: f32,
    pub color: CssColor,
    pub inherits_color: bool,
    pub text_align: TextAlign,
    pub white_space: WhiteSpace,
    pub word_break: WordBreak,
    pub text_overflow: TextOverflow,
    pub text_shadow: Option<ComputedTextShadow>,
    // Motion
    pub transitions: Vec<TransitionSpec>,
    pub animations: Vec<AnimationSpec>,
    // Game extensions
    pub design_canvas: Option<DesignCanvas>,
    pub border_image_source: Option<String>,
    pub nine_slice: Option<NineSlice>,
    pub image_rect: Option<ImageRect>,
    pub image_tint: CssColor,
    pub custom_vars: BTreeMap<String, String>,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        let zero = Dimension::Length(Length::ZERO);
        Self {
            display: Display::Flex,
            position: Position::Relative,
            box_sizing: BoxSizing::BorderBox,
            top: Dimension::Auto,
            right: Dimension::Auto,
            bottom: Dimension::Auto,
            left: Dimension::Auto,
            width: Dimension::Auto,
            height: Dimension::Auto,
            min_width: Dimension::Auto,
            min_height: Dimension::Auto,
            max_width: Dimension::Auto,
            max_height: Dimension::Auto,
            aspect_ratio: None,
            margin: [zero.clone(), zero.clone(), zero.clone(), zero.clone()],
            padding: [zero.clone(), zero.clone(), zero.clone(), zero.clone()],
            row_gap: zero.clone(),
            column_gap: zero.clone(),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dimension::Auto,
            align_items: AlignItems::Stretch,
            align_self: AlignSelf::Auto,
            align_content: AlignContent::Stretch,
            justify_content: JustifyContent::FlexStart,
            justify_items: AlignItems::Stretch,
            justify_self: AlignSelf::Auto,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_auto_flow: GridAutoFlow::Row,
            grid_auto_columns: Vec::new(),
            grid_auto_rows: Vec::new(),
            grid_column: GridPlacement::default(),
            grid_row: GridPlacement::default(),
            overflow: ComputedOverflow::default(),
            z_index: 0,
            background_color: CssColor::TRANSPARENT,
            background_image: BackgroundImageValue::None,
            border: ComputedBorder::default(),
            border_radius_dims: [zero.clone(), zero.clone(), zero.clone(), zero],
            outline_width: 0.0,
            outline_color: CssColor::TRANSPARENT,
            outline_offset: 0.0,
            box_shadows: Vec::new(),
            opacity: 1.0,
            visibility: Visibility::Visible,
            transform_ops: Vec::new(),
            transform_origin: [
                Dimension::Length(Length::percent(50.0)),
                Dimension::Length(Length::percent(50.0)),
            ],
            transform: ComputedTransform::default(),
            transform_animated: false,
            pointer_events: PointerEvents::Auto,
            cursor: CursorKind::Auto,
            font_family: String::new(),
            font_size: 16.0,
            font_weight: 400,
            line_height: None,
            letter_spacing: 0.0,
            color: CssColor::WHITE,
            inherits_color: true,
            text_align: TextAlign::Left,
            white_space: WhiteSpace::Normal,
            word_break: WordBreak::Normal,
            text_overflow: TextOverflow::Clip,
            text_shadow: None,
            transitions: Vec::new(),
            animations: Vec::new(),
            design_canvas: None,
            border_image_source: None,
            nine_slice: None,
            image_rect: None,
            image_tint: CssColor::WHITE,
            custom_vars: BTreeMap::new(),
        }
    }
}

impl ComputedStyle {
    /// Inherit inheritable CSS properties and `--custom` tokens from a parent node.
    pub fn inherit_from(parent: &Self) -> Self {
        Self {
            color: parent.color,
            font_family: parent.font_family.clone(),
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            line_height: parent.line_height,
            letter_spacing: parent.letter_spacing,
            text_align: parent.text_align,
            white_space: parent.white_space,
            word_break: parent.word_break,
            text_shadow: parent.text_shadow,
            visibility: parent.visibility,
            pointer_events: parent.pointer_events,
            cursor: parent.cursor,
            design_canvas: parent.design_canvas,
            custom_vars: parent.custom_vars.clone(),
            ..Self::default()
        }
    }

    fn resolve_shadow_base(
        offset_x: &Dimension,
        offset_y: &Dimension,
        blur: &Dimension,
        ctx: &StyleContext,
    ) -> (f32, f32, f32) {
        (
            ctx.resolve_dimension_px(offset_x, 0.0).unwrap_or(0.0),
            ctx.resolve_dimension_px(offset_y, 0.0).unwrap_or(0.0),
            ctx.resolve_dimension_px(blur, 0.0).unwrap_or(0.0).max(0.0),
        )
    }

    pub fn resolve_box_shadow(spec: &BoxShadowSpec, ctx: &StyleContext) -> ComputedBoxShadow {
        let (offset_x, offset_y, blur) =
            Self::resolve_shadow_base(&spec.offset_x, &spec.offset_y, &spec.blur, ctx);
        ComputedBoxShadow {
            offset_x,
            offset_y,
            blur,
            spread: ctx.resolve_dimension_px(&spec.spread, 0.0).unwrap_or(0.0),
            color: spec.color,
            inset: spec.inset,
        }
    }

    pub fn resolve_text_shadow(spec: &TextShadowSpec, ctx: &StyleContext) -> ComputedTextShadow {
        let (offset_x, offset_y, blur) =
            Self::resolve_shadow_base(&spec.offset_x, &spec.offset_y, &spec.blur, ctx);
        ComputedTextShadow {
            offset_x,
            offset_y,
            blur,
            color: spec.color,
        }
    }
}

pub fn interpolate_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

pub fn interpolate_color(a: CssColor, b: CssColor, t: f32) -> CssColor {
    a.lerp(b, t)
}

pub fn interpolate_transform(
    a: ComputedTransform,
    b: ComputedTransform,
    t: f32,
) -> ComputedTransform {
    let t = t.clamp(0.0, 1.0);
    ComputedTransform {
        translate_x: interpolate_f32(a.translate_x, b.translate_x, t),
        translate_y: interpolate_f32(a.translate_y, b.translate_y, t),
        scale_x: interpolate_f32(a.scale_x, b.scale_x, t),
        scale_y: interpolate_f32(a.scale_y, b.scale_y, t),
        rotate_deg: interpolate_f32(a.rotate_deg, b.rotate_deg, t),
        origin_x: interpolate_f32(a.origin_x, b.origin_x, t),
        origin_y: interpolate_f32(a.origin_y, b.origin_y, t),
    }
}

/// Source provenance of a matched CSS declaration for DevTools style tracing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleMatchInfo {
    pub selector: String,
    pub specificity: Specificity,
    pub source_file: String,
    pub line: u32,
    pub col: u32,
    pub raw_value: String,
    pub important: bool,
}

impl RuleMatchInfo {
    pub fn from_loc(
        selector: impl Into<String>,
        specificity: Specificity,
        loc: &SourceLoc,
        raw_value: impl Into<String>,
        important: bool,
    ) -> Self {
        Self {
            selector: selector.into(),
            specificity,
            source_file: loc.file.clone(),
            line: loc.line,
            col: loc.col,
            raw_value: raw_value.into(),
            important,
        }
    }
}

pub type TraceEntry = PropertyTrace;

/// Computed property trace showing final value, winning rule, and overridden rules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyTrace {
    pub property: String,
    pub final_value: String,
    pub inherited: bool,
    pub winner: Option<RuleMatchInfo>,
    pub overridden: Vec<RuleMatchInfo>,
}

/// DevTools-style computed style trace for a DOM node.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleTrace {
    pub properties: BTreeMap<String, PropertyTrace>,
}
