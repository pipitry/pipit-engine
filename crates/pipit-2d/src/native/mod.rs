//! Pure Rust scene data. A camera describes one pass; the host owns its
//! attachment, texture table and persistent instance buffer.
//!
//! ```
//! use pipit_2d::native::*;
//!
//! let size = [640, 360];
//! let view = Viewport::full(size);
//! let camera = Camera2d::new(size, view, view.into(), [0., 0.], 1.,
//!                            LoadOp::Clear([0., 0., 0., 1.])).unwrap();
//! let mut scene = Scene2dBatcher::with_capacity(1);
//! let sprites = [Sprite2d::default()];
//! let frame = scene.prepare(&camera, &sprites).unwrap();
//! assert_eq!(frame.batches[0].count, 1);
//! assert_eq!(frame.upload().unwrap().len(), size_of::<QuadInstance>());
//! // After a successful upload, reuse the same storage buffer.
//! assert!(!scene.prepare(&camera, &sprites).unwrap().dirty);
//! ```
#![forbid(unsafe_code)]

mod abi;
mod arena;
mod batch;
mod camera;
mod commands;
mod submission;
pub use submission::{ReserveSubmission, SubmissionId, SubmissionQueue, SubmissionToken};
#[cfg(feature = "gpu")]
pub mod gpu;
#[cfg(feature = "sdl")]
pub mod sdl;
pub use commands::*;
pub mod color;
pub mod hierarchy;
pub mod resources;
pub mod transform;

pub use abi::{PresentUniform, QuadInstance, QuadUniform};
pub use batch::{BatchError, BlendMode, DrawBatch, PreparedScene, Scene2dBatcher, Sprite2d};
pub use camera::{Area, Camera2d, LoadOp, Rect, Scissor, Viewport};
pub use color::{Color, LinearRgba, Srgba};
pub use hierarchy::{HierarchyError, NodeId, SceneGraph};
pub use transform::{
    GlobalTransform2d, InheritedVisibility, Transform2d, ViewVisibility, Visibility,
};

/// Offline Slang sources. Preserve the relative `common.slang` include.
#[allow(
    clippy::disallowed_macros,
    reason = "embedded pipeline sources belong to the rendering engine, not an asset pack"
)]
pub mod shaders {
    pub const COMMON: &str = include_str!("../../shaders/common.slang");
    pub const VERTEX: &str = include_str!("../../shaders/vertex.slang");
    pub const QUAD: &str = include_str!("../../shaders/quad.slang");
    pub const PRESENT: &str = include_str!("../../shaders/present.slang");
}
