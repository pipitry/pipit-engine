//! Device-independent contracts and the optional native SDL implementation.
//! Pixel coordinates are integers from the top left.
#![forbid(unsafe_code)]

#[cfg(feature = "gpu")]
pub use crate::native::graphics::*;
#[cfg(any(feature = "gpu", test))]
pub use pipit_gpu::GraphicsStats;
#[cfg(any(feature = "gpu", test))]
pub(crate) use pipit_gpu::backend::{queue, state};
pub use pipit_gpu::{
    AddressMode, Attribute, Blend, BufferKind, CustomDrawPass, DepthLoad, DepthTest, DrawBinding,
    DrawStream, Filter, IndexFormat, IndexStream, LoadOp, PipelineDesc, PresentOutcome, Program,
    Rect, SampleCount, Scissor, StageSpec, TextureDesc, TextureFormat, TextureKind, TextureUsage,
    Viewport, pshd,
};
#[cfg(feature = "gpu")]
pub use pipit_gpu::{
    ComputePipelineId, CustomPipelineId, DeviceId, GpuBufferId, GpuSamplerId, GpuTextureId,
    ReadbackId, RenderTargets, WriteTextureFormat,
};
#[cfg(test)]
pub(crate) mod tests;
