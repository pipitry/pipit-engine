//! Pure-Rust retained DOM kernel for Pipit UI v2.
//!
//! `pipit_ui::dom` has zero Bevy, wgpu, or game-crate dependencies. It provides a
//! versioned [`SlotMap`](slotmap::SlotMap) node tree, 4-stage dirty pipeline
//! (`ANIM | STYLE | LAYOUT | PAINT`), incremental Taffy layout, GPU-agnostic
//! [`DisplayList`], input/focus/action dispatch, dev CSS hot-reload, and
//! headless `dom_snapshot()` / `style_trace()` observability.

pub use pipit_css as css;

pub mod anim;
pub mod component;
pub mod display;
pub mod document;
mod document_input;
mod document_order;
mod document_pipeline;
mod document_scroll;
pub mod event;
pub mod inspect;
pub mod layout;
mod layout_style;
pub mod node;
mod restyle;
pub mod sheet;

#[cfg(test)]
mod hardening;
#[cfg(test)]
mod tests;

pub use component::{KeyedList, RetainedComponent};
pub use display::{CanvasSlotInfo, DisplayCommand, DisplayList, HitEntry, HitTestTree};
pub use document::{Document, ReorderError};
pub use event::{ActionBus, Key, PointerButton, UiInputEvent};
pub use inspect::{DomNodeSnapshot, DomSnapshot, LayoutWarning, LayoutWarningKind};
pub use node::{LayoutBox, Node, NodeKind, PseudoState};
pub use sheet::{Sheet, SheetId};

use serde::{Deserialize, Serialize};
use slotmap::new_key_type;

new_key_type! {
    /// Generational, dangling-safe DOM node identifier.
    pub struct NodeId;
}

/// Normal per-tick reap budget and maximum backlog carried into the next tick.
pub const REAP_NODES: usize = 64;

/// Opaque identifier for a custom GPU/canvas slot (`<canvas slot-id="..."/>`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomSlotId(pub String);

/// 4-stage dirty bitmask governing incremental updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Dirty(u8);

impl Dirty {
    pub const NONE: Self = Self(0);
    pub const ANIM: Self = Self(1 << 0);
    pub const STYLE: Self = Self(1 << 1);
    pub const LAYOUT: Self = Self(1 << 2);
    pub const PAINT: Self = Self(1 << 3);
    pub const ALL: Self = Self(0b1111);

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

impl std::ops::BitOr for Dirty {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

/// Output of [`Document::update`] used by the host for idle sleep scheduling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameState {
    /// `true` when visuals or layout changed this frame and the surface must repaint.
    pub needs_redraw: bool,
    /// Earliest timestamp (ms) when an active animation or deferred reap needs another tick.
    pub next_wake_ms: Option<u64>,
}

/// Safe-area insets in logical pixels (`[top, right, bottom, left]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SafeAreaInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// Logical viewport metrics passed into [`Document::update`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub scale_factor: f32,
    pub rem_px: f32,
    pub safe_area: SafeAreaInsets,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 1280.0,
            height: 720.0,
            scale_factor: 1.0,
            rem_px: 16.0,
            safe_area: SafeAreaInsets::default(),
        }
    }
}

impl Viewport {
    fn layout(self, safe: bool) -> Self {
        if safe && self.safe_area != Default::default() {
            let [width, height] = self.safe_size();
            if width > 0. && height > 0. {
                return Self {
                    width,
                    height,
                    ..self
                };
            }
        }
        self
    }

    pub fn safe_size(self) -> [f32; 2] {
        let a = self.safe_area;
        [
            self.width - a.left - a.right,
            self.height - a.top - a.bottom,
        ]
    }

    pub fn style_context(self) -> pipit_css::StyleContext {
        pipit_css::StyleContext {
            viewport_width: self.width,
            viewport_height: self.height,
            rem_px: self.rem_px,
            safe_area: [
                self.safe_area.top,
                self.safe_area.right,
                self.safe_area.bottom,
                self.safe_area.left,
            ],
        }
    }
}

/// Parameters passed to a [`TextMeasurer`] when Taffy sizes a text leaf.
#[derive(Clone, Debug)]
pub struct TextMeasureRequest<'a> {
    pub node: NodeId,
    pub text: &'a str,
    pub font_family: &'a str,
    pub font_size: f32,
    pub font_weight: u16,
    pub line_height: Option<f32>,
    pub letter_spacing: f32,
    pub white_space: pipit_css::WhiteSpace,
    pub word_break: pipit_css::WordBreak,
    pub max_width: Option<f32>,
    pub scale_factor: f32,
}

/// Measured text box returned to Taffy in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMeasureResult {
    pub width: f32,
    pub height: f32,
}

/// Abstract text measurement backend so `pipit_ui::dom` stays independent of any font/GPU crate.
pub trait TextMeasurer {
    fn measure(&mut self, req: &TextMeasureRequest<'_>) -> TextMeasureResult;
}

/// Deterministic approximate text measurer for headless tests and offline `ui-inspect`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ApproximateTextMeasurer;

impl TextMeasurer for ApproximateTextMeasurer {
    fn measure(&mut self, req: &TextMeasureRequest<'_>) -> TextMeasureResult {
        if req.text.is_empty() {
            return TextMeasureResult {
                width: 0.0,
                height: req.line_height.unwrap_or(req.font_size * 1.2),
            };
        }
        let line_h = req.line_height.unwrap_or(req.font_size * 1.25);
        let char_advance = |ch: char| -> f32 {
            let base = if ch as u32 > 0x2E7F {
                req.font_size * 1.0
            } else if ch.is_ascii_whitespace() {
                req.font_size * 0.35
            } else {
                req.font_size * 0.56
            };
            base + req.letter_spacing
        };
        let mut max_line_w = 0.0f32;
        let mut lines = 0u32;
        for raw_line in req.text.split('\n') {
            match req.max_width {
                Some(max_w) if !matches!(req.white_space, pipit_css::WhiteSpace::NoWrap) => {
                    let limit = max_w.max(req.font_size);
                    let mut cur_w = 0.0f32;
                    lines += 1;
                    for ch in raw_line.chars() {
                        let adv = char_advance(ch);
                        if cur_w > 0.0 && cur_w + adv > limit {
                            max_line_w = max_line_w.max(cur_w);
                            cur_w = adv;
                            lines += 1;
                        } else {
                            cur_w += adv;
                        }
                    }
                    max_line_w = max_line_w.max(cur_w);
                }
                _ => {
                    let w: f32 = raw_line.chars().map(char_advance).sum();
                    max_line_w = max_line_w.max(w);
                    lines += 1;
                }
            }
        }
        TextMeasureResult {
            width: max_line_w.ceil(),
            height: (lines.max(1) as f32 * line_h).ceil(),
        }
    }
}
