//! Both public entry points use the same transaction. Only the legacy
//! callback can see the inner SDL frame; generic callers get a fresh brand.
use super::{Brand, Frame, GraphicsDevice};
use pipit_gpu::*;
use std::marker::PhantomData;

pub struct TransactionFrame<'f, 'id, 'tx> {
    pub(super) inner: Frame<'f, 'id>,
    _transaction: Brand<'tx>,
}

impl<'f, 'id> Frame<'f, 'id> {
    pub(super) fn record(
        self,
        record: impl for<'tx> FnOnce(&mut TransactionFrame<'f, 'id, 'tx>) -> Result<(), Error>,
    ) -> Result<Self, Error> {
        let mut frame = TransactionFrame {
            inner: self,
            _transaction: PhantomData,
        };
        record(&mut frame)?;
        Ok(frame.inner)
    }
}

impl GpuFrame for TransactionFrame<'_, '_, '_> {
    fn write_buffer(&mut self, id: GpuBufferId, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.inner.write_buffer(id, offset, data)
    }
    fn write_texture(&mut self, id: GpuTextureId, data: &[u8]) -> Result<(), Error> {
        self.inner.write_texture(id, data)
    }
    fn patch_texture(&mut self, id: GpuTextureId, rect: Rect, data: &[u8]) -> Result<(), Error> {
        self.inner.patch_texture(id, rect, data)
    }
    fn attachment_pass(&mut self, targets: RenderTargets) -> Result<(), Error> {
        self.inner.attachment_pass(targets)
    }
    fn custom_pass(
        &mut self,
        id: CustomPipelineId<'_>,
        targets: RenderTargets,
        pass: &CustomDrawPass<'_>,
    ) -> Result<(), Error> {
        self.inner.custom_pass(id, targets, pass)
    }
    fn dispatch(
        &mut self,
        id: ComputePipelineId,
        dispatch: &ComputeDispatch<'_>,
    ) -> Result<(), Error> {
        self.inner.dispatch(id, dispatch)
    }
    fn download_region(
        &mut self,
        image: GpuTextureId,
        rect: Rect,
        dst: ReadbackId,
    ) -> Result<(), Error> {
        self.inner.download_region(image, rect, dst)
    }
    fn download_buffer(&mut self, range: BufferRange, dst: ReadbackId) -> Result<(), Error> {
        self.inner.download_buffer(range, dst)
    }
}

// The legacy SDL entry point can share encoders without exposing a branded frame's inner value.
impl GpuFrame for Frame<'_, '_> {
    fn write_buffer(&mut self, id: GpuBufferId, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.write_buffer(id, offset, data)
    }
    fn write_texture(&mut self, id: GpuTextureId, data: &[u8]) -> Result<(), Error> {
        self.write_texture(id, data)
    }
    fn patch_texture(&mut self, id: GpuTextureId, rect: Rect, data: &[u8]) -> Result<(), Error> {
        self.patch_texture(id, rect, data)
    }
    fn attachment_pass(&mut self, targets: RenderTargets) -> Result<(), Error> {
        self.attachment_pass(targets)
    }
    fn custom_pass(
        &mut self,
        id: CustomPipelineId<'_>,
        targets: RenderTargets,
        pass: &CustomDrawPass<'_>,
    ) -> Result<(), Error> {
        self.custom_pass(id, targets, pass)
    }
    fn dispatch(
        &mut self,
        id: ComputePipelineId,
        dispatch: &ComputeDispatch<'_>,
    ) -> Result<(), Error> {
        self.dispatch(id, dispatch)
    }
    fn download_region(
        &mut self,
        image: GpuTextureId,
        rect: Rect,
        dst: ReadbackId,
    ) -> Result<(), Error> {
        self.download_region(image, rect, dst)
    }
    fn download_buffer(&mut self, range: BufferRange, dst: ReadbackId) -> Result<(), Error> {
        self.download_buffer(range, dst)
    }
}

impl DeviceIdentity for GraphicsDevice<'_> {
    fn identity(&self) -> DeviceId {
        self.token.identity()
    }
}

impl<'id> GpuDevice for GraphicsDevice<'id> {
    type Frame<'f, 'tx>
        = TransactionFrame<'f, 'id, 'tx>
    where
        Self: 'f;
    fn format(&self) -> pshd::Format {
        self.format()
    }
    fn formats(&self) -> &[pshd::Format] {
        self.formats()
    }
    fn driver(&self) -> &str {
        self.driver()
    }
    fn stats(&self) -> GraphicsStats {
        self.stats()
    }
    fn padded_upload(&self, bytes: u32) -> Result<u32, Error> {
        self.padded_upload(bytes)
    }
    fn supports_sampling(&self, format: TextureFormat) -> bool {
        self.supports_sampling(format)
    }
    fn supports_texture(&self, desc: TextureDesc) -> bool {
        self.supports_texture(desc)
    }
    fn gpu_buffer(&mut self, kind: BufferKind, bytes: u32) -> Result<GpuBufferId, Error> {
        self.gpu_buffer(kind, bytes)
    }
    fn gpu_texture(&mut self, desc: TextureDesc) -> Result<GpuTextureId, Error> {
        self.gpu_texture(desc)
    }
    fn gpu_sampler(&mut self, filter: Filter, address: AddressMode) -> Result<GpuSamplerId, Error> {
        self.gpu_sampler(filter, address)
    }
    fn release_buffer(&mut self, id: GpuBufferId) -> Result<(), Error> {
        self.release_buffer(id)
    }
    fn release_texture(&mut self, id: GpuTextureId) -> Result<(), Error> {
        self.release_texture(id)
    }
    fn release_sampler(&mut self, id: GpuSamplerId) -> Result<(), Error> {
        self.release_sampler(id)
    }
    fn custom_pipeline<'p>(
        &mut self,
        program: &'p Program<'p>,
        desc: PipelineDesc<'_>,
    ) -> Result<CustomPipelineId<'p>, Error> {
        self.custom_pipeline(program, desc)
    }
    fn release_custom_pipeline(&mut self, id: CustomPipelineId<'_>) -> Result<(), Error> {
        self.release_custom_pipeline(id)
    }
    fn compute_pipeline(
        &mut self,
        kernel: &ComputeKernel<'_>,
        writes: &[WriteTextureFormat],
    ) -> Result<ComputePipelineId, Error> {
        self.compute_pipeline(kernel, writes)
    }
    fn release_compute_pipeline(&mut self, id: ComputePipelineId) -> Result<(), Error> {
        self.release_compute_pipeline(id)
    }
    fn frame<'f>(
        &'f mut self,
        record: impl for<'tx> FnOnce(&mut Self::Frame<'f, 'tx>) -> Result<(), Error>,
    ) -> Result<Receipt, Error> {
        self.record_frame(record)
    }
    fn completed(&mut self, wait: bool) -> Result<u64, Error> {
        self.completed(wait)
    }
    fn read_texture(&mut self, image: GpuTextureId, dst: &mut [u8]) -> Result<(), Error> {
        self.read_texture(image, dst)
    }
    fn read_buffer(&mut self, range: BufferRange, dst: &mut [u8]) -> Result<(), Error> {
        self.read_buffer(range, dst)
    }
    fn reserve_readback(&mut self, bytes: u32) -> Result<ReadbackId, Error> {
        self.reserve_readback(bytes)
    }
    fn map_readback(&mut self, id: ReadbackId, dst: &mut [u8]) -> Result<bool, Error> {
        self.map_readback(id, dst)
    }
    fn map_readback_wait(&mut self, id: ReadbackId, dst: &mut [u8]) -> Result<(), Error> {
        self.map_readback_wait(id, dst)
    }
    fn release_readback(&mut self, id: ReadbackId) -> Result<(), Error> {
        self.release_readback(id)
    }
    fn recover(&mut self) -> Result<(), Error> {
        self.recover()
    }
}

#[cfg(feature = "window")]
impl<'id> PresentDevice for GraphicsDevice<'id> {
    type Target<'w> = super::ClaimedWindow<'w, 'id>;
    fn present_texture<'w>(
        &mut self,
        target: &mut Self::Target<'w>,
        source: GpuTextureId,
    ) -> Result<PresentOutcome, Error> {
        self.present_texture(target, source)
    }
    /// Outer error: frame failed. Inner error: frame committed but presentation failed.
    fn frame_and_present<'f, 'w>(
        &'f mut self,
        target: &mut Self::Target<'w>,
        source: GpuTextureId,
        record: impl for<'tx> FnOnce(&mut Self::Frame<'f, 'tx>) -> Result<(), Error>,
    ) -> Result<Result<bool, Error>, Error> {
        self.record_and_present(target, source, record)
    }
}
