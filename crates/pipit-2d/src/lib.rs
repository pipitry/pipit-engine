//! Backend-independent cameras, ordered sprite batches and shader data in [`native`].
pub mod native;
pub use native::{Camera2d, QuadInstance, Scene2dBatcher, Sprite2d};

pub mod prelude {
    pub use crate::native::*;
}
