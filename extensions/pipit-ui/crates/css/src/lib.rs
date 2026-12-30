//! Strict, fail-fast Game CSS subset engine for Pipit UI v2.
//!
//! `pipit-css` has zero Bevy, wgpu, or game-specific dependencies. It parses
//! CSS into an indexed [`Stylesheet`], validates every selector, property, and
//! value against an explicit whitelist with `<file>:<line>:<col>` diagnostics,
//! resolves cascades and custom properties into [`ComputedStyle`], and records
//! rule provenance for DevTools-style [`StyleTrace`] inspection.

pub mod affine;
pub mod color;
pub mod computed;
pub mod lexer;
pub mod parser;
pub mod properties;
pub(crate) mod properties_complex;
pub(crate) mod properties_parse;
pub mod resolve;
pub mod selector;
pub(crate) mod shorthands;
pub(crate) mod trace;
pub mod value;
pub(crate) mod var_expand;

#[cfg(test)]
mod tests;

pub use affine::Affine2D;

pub use color::CssColor;
pub use computed::{
    ComputedBorder, ComputedBoxShadow, ComputedFontWeight, ComputedOverflow, ComputedStyle,
    ComputedTextShadow, ComputedTransform, PropertyTrace, RuleMatchInfo, StyleContext,
    StyleResolver, StyleTrace, TraceEntry, interpolate_color, interpolate_f32,
    interpolate_transform,
};
pub use parser::{parse_inline_declarations, parse_stylesheet, parse_stylesheet_with_registry};
pub use properties::{
    CustomPropertyPlugin, PropertyId, PropertyRegistry, PropertyValue, is_inherited_property,
};
pub use selector::{
    Combinator, CompoundSelector, ElementView, PseudoClass, Selector, SelectorIndex, SelectorList,
    Specificity,
};
pub use trace::format_computed_property;
pub use value::{
    AXIS_ALIGNED_EPS, AlignContent, AlignItems, AlignSelf, AnimationDirection, AnimationFillMode,
    AnimationIterationCount, AnimationSpec, BoxShadowSpec, BoxSizing, CalcExpr, CursorKind,
    DesignCanvas, Dimension, Display, FlexDirection, FlexWrap, GridAutoFlow, GridPlacement,
    GridTrack, ImageRect, JustifyContent, Length, LengthUnit, LinearGradient, NineSlice, Overflow,
    PointerEvents, Position, SafeAreaInset, TextAlign, TextOverflow, TextShadowSpec,
    TimingFunction, TransformOp, TransitionSpec, Visibility, WhiteSpace, WordBreak,
    is_axis_aligned_angle,
};

use serde::{Deserialize, Serialize};
use std::fmt;

/// Source location for diagnostics and DevTools style tracing.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceLoc {
    pub file: String,
    pub line: u32,
    pub col: u32,
}

impl SourceLoc {
    pub fn new(file: impl Into<String>, line: u32, col: u32) -> Self {
        Self {
            file: file.into(),
            line,
            col,
        }
    }
}

impl fmt::Display for SourceLoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file, self.line, self.col)
    }
}

/// Structured fail-fast CSS error with exact file/line/column coordinates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CssError {
    pub loc: SourceLoc,
    pub message: String,
}

impl CssError {
    pub fn new(file: impl Into<String>, line: u32, col: u32, message: impl Into<String>) -> Self {
        Self {
            loc: SourceLoc::new(file, line, col),
            message: message.into(),
        }
    }
}

impl fmt::Display for CssError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.loc, self.message)
    }
}

impl std::error::Error for CssError {}

/// A single validated CSS declaration with its source metadata.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Declaration {
    pub property: PropertyId,
    pub raw_value: String,
    pub value: PropertyValue,
    pub important: bool,
    pub loc: SourceLoc,
}

/// A parsed CSS style rule (`selector { declarations }`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StyleRule {
    pub selector_text: String,
    pub selectors: SelectorList,
    pub declarations: Vec<Declaration>,
    pub loc: SourceLoc,
    pub order: u32,
}

/// A single stop inside `@keyframes`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyframeStop {
    /// Normalized offset in `0.0..=1.0`.
    pub offset: f32,
    pub declarations: Vec<Declaration>,
    pub loc: SourceLoc,
}

/// A parsed `@keyframes <name> { ... }` rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyframesRule {
    pub name: String,
    pub stops: Vec<KeyframeStop>,
    pub loc: SourceLoc,
}

/// A parsed, validated, and selector-indexed CSS stylesheet.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stylesheet {
    pub source_file: String,
    pub rules: Vec<StyleRule>,
    pub keyframes: Vec<KeyframesRule>,
    #[serde(skip)]
    pub index: SelectorIndex,
}

impl Stylesheet {
    pub fn rebuild_index(&mut self) {
        self.index = SelectorIndex::build(&self.rules);
    }

    pub fn keyframes(&self, name: &str) -> Option<&KeyframesRule> {
        self.keyframes.iter().rfind(|kf| kf.name == name)
    }
}
