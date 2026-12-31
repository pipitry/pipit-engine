use crate::*;
use std::rc::{Rc, Weak};

/// A cache key that keeps the address unique but not the session alive.
#[derive(Clone)]
pub struct DeviceId(Weak<()>);

impl DeviceId {
    pub fn check<G: DeviceIdentity + ?Sized>(&self, device: &G) -> Result<(), Error> {
        if self.0.strong_count() != 0 && self.0.ptr_eq(&device.identity().0) {
            Ok(())
        } else {
            Err(Error::Graphics("foreign graphics device"))
        }
    }
}

/// One non-cloneable token per device session. Never store it in a resource.
#[derive(Default)]
#[doc(hidden)]
pub struct DeviceToken(Rc<()>);

impl DeviceIdentity for DeviceToken {
    fn identity(&self) -> DeviceId {
        DeviceId(Rc::downgrade(&self.0))
    }
}

pub trait DeviceIdentity {
    fn identity(&self) -> DeviceId;
}

/// Commands recorded in order. An error aborts the whole transaction.
pub trait GpuFrame {
    fn write_buffer(&mut self, id: GpuBufferId, offset: u32, data: &[u8]) -> Result<(), Error>;
    fn write_texture(&mut self, id: GpuTextureId, data: &[u8]) -> Result<(), Error>;
    fn patch_texture(&mut self, id: GpuTextureId, rect: Rect, data: &[u8]) -> Result<(), Error>;
    fn attachment_pass(&mut self, targets: RenderTargets) -> Result<(), Error>;
    fn custom_pass(
        &mut self,
        id: CustomPipelineId<'_>,
        targets: RenderTargets,
        pass: &CustomDrawPass<'_>,
    ) -> Result<(), Error>;
    fn dispatch(
        &mut self,
        id: ComputePipelineId,
        dispatch: &ComputeDispatch<'_>,
    ) -> Result<(), Error>;
    fn download_region(
        &mut self,
        image: GpuTextureId,
        rect: Rect,
        dst: ReadbackId,
    ) -> Result<(), Error>;
    fn download_buffer(&mut self, range: BufferRange, dst: ReadbackId) -> Result<(), Error>;
}

/// A device session. Implementations must keep the transaction brand invariant
/// and private: callbacks may nest on other devices, never exchange frames.
/// Submission is not completion; wait for readbacks separately.
///
/// Even two devices of exactly the same type cannot exchange transactions.
/// ```compile_fail,E0521
/// use pipit_gpu::{Error, GpuDevice};
/// fn exchange<G: GpuDevice>(a: &mut G, b: &mut G) -> Result<(), Error> {
///     let _ = a.frame(|fa| {
///         let _ = b.frame(|fb| { std::mem::swap(fa, fb); Ok(()) })?;
///         Ok(())
///     })?;
///     Ok(())
/// }
/// ```
///
/// ```compile_fail,E0521
/// use pipit_gpu::{Error, GpuDevice};
/// fn escape<G: GpuDevice>(device: &mut G) -> Result<(), Error> {
///     let mut saved = None;
///     let _ = device.frame(|f| { saved = Some(f); Ok(()) })?;
///     drop(saved);
///     Ok(())
/// }
/// ```
pub trait GpuDevice: DeviceIdentity + Sized {
    type Frame<'f, 'tx>: GpuFrame
    where
        Self: 'f;
    fn format(&self) -> pshd::Format;
    /// Supported payload formats in preference order.
    fn formats(&self) -> &[pshd::Format];
    fn driver(&self) -> &str;
    fn stats(&self) -> GraphicsStats;
    fn padded_upload(&self, bytes: u32) -> Result<u32, Error>;
    fn supports_sampling(&self, format: TextureFormat) -> bool;
    fn supports_texture(&self, desc: TextureDesc) -> bool;
    fn gpu_buffer(&mut self, kind: BufferKind, bytes: u32) -> Result<GpuBufferId, Error>;
    fn gpu_texture(&mut self, desc: TextureDesc) -> Result<GpuTextureId, Error>;
    fn gpu_sampler(&mut self, filter: Filter, address: AddressMode) -> Result<GpuSamplerId, Error>;
    fn release_buffer(&mut self, id: GpuBufferId) -> Result<(), Error>;
    fn release_texture(&mut self, id: GpuTextureId) -> Result<(), Error>;
    fn release_sampler(&mut self, id: GpuSamplerId) -> Result<(), Error>;
    fn custom_pipeline<'p>(
        &mut self,
        program: &'p Program<'p>,
        desc: PipelineDesc<'_>,
    ) -> Result<CustomPipelineId<'p>, Error>;
    fn release_custom_pipeline(&mut self, id: CustomPipelineId<'_>) -> Result<(), Error>;
    fn compute_pipeline(
        &mut self,
        kernel: &ComputeKernel<'_>,
        writes: &[WriteTextureFormat],
    ) -> Result<ComputePipelineId, Error>;
    fn release_compute_pipeline(&mut self, id: ComputePipelineId) -> Result<(), Error>;
    fn frame<'f>(
        &'f mut self,
        record: impl for<'tx> FnOnce(&mut Self::Frame<'f, 'tx>) -> Result<(), Error>,
    ) -> Result<Receipt, Error>;
    fn completed(&mut self, wait: bool) -> Result<u64, Error>;
    fn read_texture(&mut self, image: GpuTextureId, dst: &mut [u8]) -> Result<(), Error>;
    fn read_buffer(&mut self, range: BufferRange, dst: &mut [u8]) -> Result<(), Error>;
    fn reserve_readback(&mut self, bytes: u32) -> Result<ReadbackId, Error>;
    fn map_readback(&mut self, id: ReadbackId, dst: &mut [u8]) -> Result<bool, Error>;
    /// Wait for both submission completion and host mapping.
    fn map_readback_wait(&mut self, id: ReadbackId, dst: &mut [u8]) -> Result<(), Error>;
    fn release_readback(&mut self, id: ReadbackId) -> Result<(), Error>;
    fn recover(&mut self) -> Result<(), Error>;
}

pub trait PresentTarget {
    fn device_id(&self) -> DeviceId;
}

pub trait PresentDevice: GpuDevice {
    type Target<'w>: PresentTarget;
    fn present_texture<'w>(
        &mut self,
        target: &mut Self::Target<'w>,
        source: GpuTextureId,
    ) -> Result<PresentOutcome, Error>;
    /// Outer error: frame failed. Inner error: frame committed but presentation failed.
    fn frame_and_present<'f, 'w>(
        &'f mut self,
        target: &mut Self::Target<'w>,
        source: GpuTextureId,
        record: impl for<'tx> FnOnce(&mut Self::Frame<'f, 'tx>) -> Result<(), Error>,
    ) -> Result<Result<bool, Error>, Error>;
}
