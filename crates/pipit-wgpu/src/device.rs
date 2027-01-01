use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub(crate) struct Buffer {
    pub raw: w::Buffer,
    pub stream: Stream,
}
pub(crate) struct Image {
    pub texture: w::Texture,
    pub view: w::TextureView,
}
#[derive(Default)]
pub(crate) struct Resources {
    pub buffers: Table<Buffer>,
    pub images: Table<Surface<Image>>,
    pub samplers: Table<w::Sampler>,
    pub custom: Table<Rc<Graphics>>,
    pub compute: Table<Rc<Compute>>,
    pub downloads: Table<readback::Shared>,
    pub readback_usage: Rc<std::cell::Cell<u64>>,
}
impl Resources {
    pub fn buffer(&self, range: BufferRange) -> Result<&Buffer, Error> {
        let buf = self.buffers.get(range.buffer)?;
        if range.capacity != buf.stream.bytes || !range.fits(1) {
            return Err(Error::Graphics("invalid buffer range"));
        }
        Ok(buf)
    }
}
/// A single owner-thread session. Resource IDs are local to this device.
pub struct GraphicsDevice {
    token: backend::DeviceToken,
    pub(crate) gpu: Native,
    pub(crate) resources: Resources,
    pub(crate) config: DeviceConfig,
    pub(crate) stats: GraphicsStats,
    pub(crate) metrics: BackendMetrics,
    pub(crate) flights: [Flight; 2],
    pub(crate) done: Arc<AtomicU64>,
    pub(crate) groups: GroupCache,
    pipelines: Pipelines,
    pub(crate) mips: mipmap::Mipmaps,
}
impl GraphicsDevice {
    /// Uses the default [StagingLimits] physical upload cap of 128 MiB per flight.
    /// For a larger budget, set `staging.upload_bytes` via [Self::with_config].
    pub fn with<R>(
        program: &Program<'_>,
        bytes: u32,
        run: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        Self::with_transfer_limits(program, bytes, bytes, run)
    }
    /// Uses the default [StagingLimits] physical upload cap of 128 MiB per flight.
    /// For a larger budget, set `staging.upload_bytes` via [Self::with_config].
    pub fn with_transfer_limits<R>(
        program: &Program<'_>,
        baseline: u32,
        max_bytes: u32,
        run: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        program.select(ShaderPolicy::Auto.formats())?;
        Self::with_config(
            DeviceConfig {
                transfer: TransferLimits {
                    baseline,
                    max_bytes,
                },
                ..Default::default()
            },
            run,
        )
    }
    /// Uses the default [StagingLimits] physical upload cap of 128 MiB per flight.
    /// For a larger budget, set `staging.upload_bytes` via [Self::with_config].
    pub fn with_compute<R>(
        kernel: &ComputeKernel<'_>,
        bytes: u32,
        run: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        kernel.select(ShaderPolicy::Auto.formats())?;
        Self::with_config(
            DeviceConfig {
                transfer: TransferLimits {
                    baseline: bytes,
                    max_bytes: bytes,
                },
                ..Default::default()
            },
            run,
        )
    }
    pub fn with_config<R>(
        config: DeviceConfig,
        run: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        run(&mut Self::new(config)?)
    }
    pub fn new(config: DeviceConfig) -> Result<Self, Error> {
        config.validate()?;
        Self::from_native(config, Native::open(config.adapter)?)
    }
    pub(crate) fn from_native(config: DeviceConfig, gpu: Native) -> Result<Self, Error> {
        if config.uniform.page_bytes as u64 > gpu.limits.max_buffer_size
            || u64::from(config.transfer.baseline).next_multiple_of(8) > gpu.limits.max_buffer_size
        {
            return Err(Error::InvalidLimits);
        }
        Ok(Self {
            gpu,
            config,
            token: Default::default(),
            resources: Default::default(),
            stats: Default::default(),
            metrics: Default::default(),
            flights: Default::default(),
            done: Default::default(),
            groups: Default::default(),
            pipelines: Default::default(),
            mips: Default::default(),
        })
    }
    pub fn metrics(&self) -> BackendMetrics {
        self.metrics
    }
    pub fn adapter_info(&self) -> w::AdapterInfo {
        self.gpu.adapter.get_info()
    }
    pub fn custom_format(&self, id: CustomPipelineId<'_>) -> Result<Format, Error> {
        Ok(self.resources.custom.get(id.key())?.format)
    }
    pub fn compute_format(&self, id: ComputePipelineId) -> Result<Format, Error> {
        Ok(self.resources.compute.get(id.key())?.format)
    }
    fn count(&mut self, format: Format) {
        if format == Format::Wgsl {
            self.metrics.wgsl_pipelines += 1
        } else {
            self.metrics.spirv_pipelines += 1
        }
    }
}
impl DeviceIdentity for GraphicsDevice {
    fn identity(&self) -> DeviceId {
        self.token.identity()
    }
}
impl GpuDevice for GraphicsDevice {
    type Frame<'f, 'tx> = Frame<'f, 'tx>;
    fn format(&self) -> Format {
        self.formats()[0]
    }
    fn formats(&self) -> &[Format] {
        self.config.shader_policy.formats()
    }
    fn driver(&self) -> &str {
        &self.gpu.name
    }
    fn stats(&self) -> GraphicsStats {
        GraphicsStats {
            recovery_required: self.stats.recovery_required || self.gpu.check().is_err(),
            ..self.stats
        }
    }
    fn padded_upload(&self, bytes: u32) -> Result<u32, Error> {
        self.config.transfer.padded(bytes)
    }
    fn supports_sampling(&self, format: TextureFormat) -> bool {
        self.supports_texture(TextureDesc {
            size: [4, 4],
            format,
            usage: TextureUsage::Sampled,
            samples: SampleCount::One,
        })
    }
    fn supports_texture(&self, d: TextureDesc) -> bool {
        self.gpu.supports(d)
    }
    fn gpu_buffer(&mut self, kind: BufferKind, bytes: u32) -> Result<GpuBufferId, Error> {
        use w::BufferUsages as U;
        let stream = Stream::aligned(kind, bytes, 4)?;
        let usage = match kind {
            BufferKind::Vertex => U::VERTEX,
            BufferKind::Index16 | BufferKind::Index32 => U::INDEX,
            BufferKind::Storage => {
                if u64::from(bytes) > self.gpu.limits.max_storage_buffer_binding_size {
                    return Err(Error::InvalidLimits);
                }
                U::STORAGE
            }
        };
        let raw = self.gpu.buffer(
            u64::from(bytes).next_multiple_of(4),
            usage | U::COPY_SRC | U::COPY_DST,
            false,
        )?;
        self.resources
            .buffers
            .insert_buffer(Buffer { raw, stream }, bytes)
    }
    fn gpu_texture(&mut self, desc: TextureDesc) -> Result<GpuTextureId, Error> {
        let handle = self.gpu.texture(desc)?;
        self.resources.images.insert_texture(Surface {
            handle,
            desc,
            contents: Contents::default(),
        })
    }
    fn gpu_sampler(&mut self, filter: Filter, address: AddressMode) -> Result<GpuSamplerId, Error> {
        let mode = match address {
            AddressMode::ClampToEdge => w::AddressMode::ClampToEdge,
            AddressMode::Repeat => w::AddressMode::Repeat,
        };
        let (filter, mipmap_filter) = match filter {
            Filter::Nearest => (w::FilterMode::Nearest, w::MipmapFilterMode::Nearest),
            Filter::Linear => (w::FilterMode::Linear, w::MipmapFilterMode::Linear),
        };
        let raw = self.gpu.scoped("create sampler", || {
            self.gpu.device.create_sampler(&w::SamplerDescriptor {
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                min_filter: filter,
                mag_filter: filter,
                mipmap_filter,
                lod_max_clamp: 32.,
                ..Default::default()
            })
        })?;
        self.resources.samplers.insert_sampler(raw)
    }
    fn release_buffer(&mut self, id: GpuBufferId) -> Result<(), Error> {
        self.resources.buffers.release(id.range().buffer)?;
        self.groups.invalidate();
        Ok(())
    }
    fn release_texture(&mut self, id: GpuTextureId) -> Result<(), Error> {
        self.resources.images.release(id.key())?;
        self.groups.invalidate();
        Ok(())
    }
    fn release_sampler(&mut self, id: GpuSamplerId) -> Result<(), Error> {
        self.resources.samplers.release(id.key())?;
        self.groups.invalidate();
        Ok(())
    }
    fn custom_pipeline<'p>(
        &mut self,
        program: &'p Program<'p>,
        desc: PipelineDesc<'_>,
    ) -> Result<CustomPipelineId<'p>, Error> {
        let p = program.select(self.formats())?;
        let pipeline = self.pipelines.graphics(
            &self.gpu,
            p,
            [program.vertex.layout, program.fragment.layout],
            desc,
            &mut self.metrics,
        )?;
        self.count(pipeline.format);
        self.resources.custom.insert_custom(pipeline, program)
    }
    fn release_custom_pipeline(&mut self, id: CustomPipelineId<'_>) -> Result<(), Error> {
        self.resources.custom.release(id.key())
    }
    fn compute_pipeline(
        &mut self,
        kernel: &ComputeKernel<'_>,
        writes: &[WriteTextureFormat],
    ) -> Result<ComputePipelineId, Error> {
        let formats = write_formats(kernel.layout(), writes)?;
        let p = kernel.select(self.formats())?;
        let pipeline =
            self.pipelines
                .compute(&self.gpu, p, kernel.layout(), formats, &mut self.metrics)?;
        self.count(pipeline.format);
        self.resources.compute.insert_compute(pipeline)
    }
    fn release_compute_pipeline(&mut self, id: ComputePipelineId) -> Result<(), Error> {
        self.resources.compute.release(id.key())
    }
    fn frame<'f>(
        &'f mut self,
        record: impl for<'tx> FnOnce(&mut Frame<'f, 'tx>) -> Result<(), Error>,
    ) -> Result<Receipt, Error> {
        let mut frame = Frame::begin(self)?;
        record(&mut frame)?;
        frame.submit()
    }
    fn completed(&mut self, wait: bool) -> Result<u64, Error> {
        self.gpu.poll(if wait {
            w::PollType::wait_indefinitely()
        } else {
            w::PollType::Poll
        })?;
        let done = self.done.load(Ordering::Acquire);
        for slot in &mut self.flights {
            slot.retire(done, &mut self.stats)
        }
        Ok(done)
    }
    fn recover(&mut self) -> Result<(), Error> {
        self.gpu.recover()?;
        self.stats.recovery_required = false;
        self.completed(false)?;
        Ok(())
    }
    fn read_texture(&mut self, id: GpuTextureId, dst: &mut [u8]) -> Result<(), Error> {
        let desc = self.resources.images.get(id.key())?.desc;
        self.read_sync(desc.transfer_bytes()?, dst, |f, s| {
            f.download_region(id, Rect::full(desc.size), s)
        })
    }
    fn read_buffer(&mut self, range: BufferRange, dst: &mut [u8]) -> Result<(), Error> {
        self.read_sync(range.bytes, dst, |f, s| f.download_buffer(range, s))
    }
    fn reserve_readback(&mut self, bytes: u32) -> Result<ReadbackId, Error> {
        if u64::from(bytes).next_multiple_of(8) > self.config.staging.readback_bytes {
            return Err(Error::InvalidLimits);
        }
        self.resources
            .downloads
            .insert_readback(Rc::new(std::cell::RefCell::new(Download::new(
                bytes,
                self.resources.readback_usage.clone(),
            )?)))
    }
    fn release_readback(&mut self, id: ReadbackId) -> Result<(), Error> {
        self.resources
            .downloads
            .get(id.key())?
            .borrow_mut()
            .cancel();
        self.resources.downloads.release(id.key())
    }
    fn map_readback(&mut self, id: ReadbackId, dst: &mut [u8]) -> Result<bool, Error> {
        self.map(id, dst, false)
    }
    fn map_readback_wait(&mut self, id: ReadbackId, dst: &mut [u8]) -> Result<(), Error> {
        if self.map(id, dst, true)? {
            Ok(())
        } else {
            Err(Error::Graphics("mapping did not complete"))
        }
    }
}
