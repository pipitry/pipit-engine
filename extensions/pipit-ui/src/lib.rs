//! Retained UI with separate input/layout and render clocks.
//!
//! Call [`UiRuntime::advance`] on **every** input tick, then decide whether to
//! call [`UiRuntime::prepare_frame`]. Consume uploads before drawing batches.
//! A frame borrows the instance storage and atlas, preventing stale UVs.
//!
//! ```compile_fail,E0499
//! use pipit_ui::{UiRuntime, Rasterizer};
//! fn race<R: Rasterizer>(ui: &mut UiRuntime<R>) {
//!     let frame = ui.prepare_frame().unwrap();
//!     ui.prepare_frame().unwrap();
//!     println!("{}", frame.instances.len());
//! }
//! ```
//!
//! ```compile_fail,E0515
//! use pipit_ui::{UiRuntime, Rasterizer};
//! fn leak<R: Rasterizer + 'static>(mut ui: UiRuntime<R>) -> &'static [u8] {
//!     ui.prepare_frame().unwrap().uploads()[0].rows().next().unwrap()
//! }
//! ```
#![cfg_attr(not(feature = "ttf"), forbid(unsafe_code))]

extern crate self as pipit_ui;

pub mod damage;
pub mod dom;
mod emit;
mod layout_read;
pub use layout_read::{GlyphRead, TextLayoutRead};
mod frame;
mod geometry;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod kit;
mod paint;
mod runtime;
#[cfg(feature = "sdl")]
pub mod sdl;
pub mod surface;
pub mod text;
mod typography;

pub use damage::{
    AdaptiveRouter, DamageRect, FrameSegment, OccluderMap, SegmentDamageTracker, SegmentDecision,
    SegmentDiff, SlotKind, TileBackendHint, UiSegment, VisibleStrips, compute_visible_strips,
    segment_frame, segment_frame_with_static, subtract_occluder,
};
pub use dom::display::{GradientColorSpace, RadialGradient};
pub use emit::UiEmitter;
pub use frame::{Batch, Frame, Image, Kind, SlotBreak, Texture, UiInstance};
pub use geometry::{Bounds, PhysicalSlot, Surface};
pub use pipit_css as css;
pub use pipit_ui_macros as macros;
pub use pipit_ui_macros::{UiTemplate, css, sheet, ui};
pub use runtime::UiRuntime;
pub use surface::{
    CameraTargetId, ImageId, SurfaceId, SurfaceMut, UiCanvasSlotGeometry, UiCanvasSlots, UiStack,
    UiSurface,
};
#[cfg(feature = "ttf")]
pub use text::Ttf;
pub use text::{FontBook, Rasterizer, WorldTextLayout};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Text(text::Error),
    MissingImage(String),
    InvalidImage(String),
    UnbalancedStack,
}

impl From<text::Error> for Error {
    fn from(value: text::Error) -> Self {
        Self::Text(value)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(err) => err.fmt(f),
            Self::MissingImage(name) => write!(f, "unregistered image: {name}"),
            Self::InvalidImage(name) => write!(f, "invalid image dimensions or region: {name}"),
            Self::UnbalancedStack => f.write_str("mismatched display list push/pop"),
        }
    }
}

impl std::error::Error for Error {}
#[cfg(test)]
mod layout_tests;
