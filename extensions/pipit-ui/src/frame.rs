use crate::{
    PhysicalSlot, Surface,
    dom::{CanvasSlotInfo, NodeId},
    text::Upload,
};
use bytemuck::{Pod, Zeroable};
use std::ops::Range;

/// Numeric values of `UiInstance::kind`. No invalid enum bit patterns on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    Panel = 0,
    Border = 1,
    Shadow = 2,
    Gradient = 3,
    Image = 4,
    Glyph = 5,
}

/// Ten 16-byte lanes, no implicit padding. Local XYWH and affine in logical
/// pixels, then viewport-space XYWH clip. See README for per-kind parameters.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct UiInstance {
    pub rect: [f32; 4],
    pub clip_rect: [f32; 4],
    pub linear: [f32; 4],
    pub translation: [f32; 2],
    pub kind: u32,
    pub flags: u32,
    pub color: [f32; 4],
    pub uv: [f32; 4],
    pub radius: [f32; 4],
    pub widths: [f32; 4],
    pub effect: [f32; 4],
    pub secondary: [f32; 4],
}

const _: () = {
    assert!(size_of::<UiInstance>() == 160);
    assert!(align_of::<UiInstance>() == 16);
    macro_rules! check_offsets {
        ($($field:ident: $byte:literal),+ $(,)?) => {
            $(assert!(std::mem::offset_of!(UiInstance, $field) == $byte);)+
        };
    }
    check_offsets! {
        rect: 0, clip_rect: 16, linear: 32, translation: 48, kind: 56, flags: 60,
        color: 64, uv: 80, radius: 96, widths: 112, effect: 128, secondary: 144,
    }
};

/// Renderer key shared with `Texture::Image` and the SDL image resolver.
pub type ImageId = u32;

/// Renderer-owned image binding and size in source pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    pub id: ImageId,
    pub size: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiSurfaceImage {
    pub image: Image,
    /// Optional source-pixel XYWH. An explicit CSS image rect takes precedence.
    pub rect: Option<crate::Bounds>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Texture {
    Solid,
    Image(ImageId),
    R8,
}

/// Contiguous paint-order group. Never merge across an intervening canvas.
#[derive(Debug, PartialEq, Eq)]
pub struct Batch {
    pub texture: Texture,
    pub scissor: [u32; 4],
    pub instances: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotBreak {
    pub node: NodeId,
    /// May equal `batches.len()` for an overlay after the final UI batch.
    pub before_batch: usize,
}

/// Borrowed frame. Upload rows before drawing.
pub struct Frame<'a> {
    /// Host redraw hint only. Changing this cannot restore a missed upload.
    pub dirty: bool,
    pub surface: Surface,
    pub instances: &'a [UiInstance],
    pub batches: &'a [Batch],
    pub canvas_slots: &'a [CanvasSlotInfo],
    pub slot_breaks: &'a [SlotBreak],
    pub atlas_size: [u32; 2],
    /// Full mirror for a newly created renderer or after missed uploads.
    pub atlas_pixels: &'a [u8],
    #[cfg(feature = "sdl")]
    pub(crate) revision: crate::sdl::Revision,
    /// Only the original emission carries a delta against its predecessor.
    #[cfg(feature = "sdl")]
    pub(crate) delta_from: Option<crate::sdl::Revision>,
    pub(crate) upload: Option<Upload<'a>>,
}

impl<'a> Frame<'a> {
    pub fn bytes(&self) -> &'a [u8] {
        bytemuck::cast_slice(self.instances)
    }

    /// One atlas: either empty or one bounding dirty rectangle.
    pub fn uploads(&self) -> &[Upload<'a>] {
        self.upload.as_slice()
    }

    pub fn physical_slots(&self) -> impl ExactSizeIterator<Item = PhysicalSlot<'a>> {
        let surface = self.surface;
        self.canvas_slots
            .iter()
            .map(move |slot| surface.project(slot))
    }
}
