//! GPU device session. PSHD selection and pipeline creation are cached, never
//! repeated for a previously used raster key. Camera and texture lifetimes
//! are independent; only an explicit Capture command schedules a download.
use super::{resources::*, *};
use pipit_gpu::{self as g, Error, GpuDevice, GpuFrame, PresentDevice, Resource};
mod execute;
mod plan;
use plan::Plan;
use std::collections::HashMap;
mod assets;
mod capture;
mod draw;
mod pool;
use assets::Assets;
use capture::Readbacks;
use draw::{Encoder, Pass, Programs};
use pool::Pool;

const INVALID: Error = Error::Graphics("invalid scene command sequence");
const UNKNOWN: Error = Error::Graphics("unknown or stale scene resource");
fn filter(mode: SamplerFilter) -> g::Filter {
    match mode {
        SamplerFilter::Linear | SamplerFilter::Trilinear => g::Filter::Linear,
        SamplerFilter::Nearest => g::Filter::Nearest,
    }
}

fn rect(r: Rect) -> g::Rect {
    g::Rect {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
    }
}

struct Store<'p> {
    id: Option<g::CustomPipelineId<'p>>,
    program: &'p g::Program<'p>,
}

pub struct Submitter<'g, 'p, G: GpuDevice> {
    queue: SubmissionQueue,
    gpu: &'g mut G,
    programs: Programs<'p>,
    store: Store<'p>,
    assets: Assets,
    pool: Pool,
    reads: Readbacks,
    pub textures: TextureRegistry,
    pub captures: CaptureQueue,
}

impl<'g, 'p, G: GpuDevice> Submitter<'g, 'p, G> {
    /// Key zero is reserved for the native quad program.
    pub fn new(
        gpu: &'g mut G,
        quad: &'p g::Program<'p>,
        store: &'p g::Program<'p>,
    ) -> Result<Self, Error> {
        let queue =
            SubmissionQueue::new().ok_or(Error::Graphics("submitter identities exhausted"))?;
        let mut programs = Programs::default();
        programs.add(0, quad, &[], &[], gpu.formats())?;
        // A device without sRGB targets can still render to ordinary UNORM views.
        let id = gpu
            .supports_texture(g::TextureDesc {
                size: [1; 2],
                format: g::TextureFormat::Rgba8UnormSrgb,
                usage: g::TextureUsage::Color,
                samples: g::SampleCount::One,
            })
            .then(|| {
                gpu.custom_pipeline(
                    store,
                    g::PipelineDesc {
                        color: g::TextureFormat::Rgba8UnormSrgb,
                        ..Default::default()
                    },
                )
            })
            .transpose()?;
        Ok(Self {
            queue,
            store: Store { id, program: store },
            gpu,
            programs,
            assets: Assets::default(),
            pool: Pool::default(),
            reads: Readbacks::default(),
            textures: TextureRegistry::new(),
            captures: CaptureQueue::new(),
        })
    }
    pub fn register(
        &mut self,
        key: u32,
        program: &'p g::Program<'p>,
        attributes: &'p [g::Attribute],
    ) -> Result<(), Error> {
        self.register_instanced(key, program, attributes, &[])
    }
    /// Register the concatenated attribute locations in two separate vertex streams.
    pub fn register_instanced(
        &mut self,
        key: u32,
        program: &'p g::Program<'p>,
        attributes: &'p [g::Attribute],
        instance: &'p [g::Attribute],
    ) -> Result<(), Error> {
        self.programs
            .add(key, program, attributes, instance, self.gpu.formats())
    }
    pub fn kernel(&mut self, key: u32, program: &g::ComputeKernel<'_>) -> Result<(), Error> {
        if self.programs.kernels.contains_key(&key) {
            return Err(Error::Graphics("duplicate kernel"));
        }
        self.programs
            .kernels
            .insert(key, self.gpu.compute_pipeline(program, &[])?);
        Ok(())
    }
    /// Wait for idle after a failed cancellation or an unfenced submission.
    /// This restores queue usability, not the contents of uncertain writes.
    /// Redraw affected targets with `LoadOp::Clear` before loading or sampling;
    /// fully initialize affected host buffers before any partial upload/read.
    /// Managed textures and instance streams are reuploaded on their next use.
    pub fn recover(&mut self) -> Result<(), Error> {
        self.gpu.recover()
    }
    pub fn stats(&self) -> g::GraphicsStats {
        self.gpu.stats()
    }
    pub fn buffer(&mut self, kind: g::BufferKind, bytes: u32) -> Result<BufferId, Error> {
        let b = self.gpu.gpu_buffer(kind, bytes)?;
        let id = BufferId(b.range().buffer);
        self.assets.buffers.insert(id, b);
        Ok(id)
    }
    pub fn release_buffer(&mut self, id: BufferId) -> Result<(), Error> {
        self.gpu
            .release_buffer(self.assets.buffers.remove(&id).ok_or(UNKNOWN)?)
    }
    /// Query native 2D sampling support without creating a texture. Check
    /// BC7 and ASTC 4x4 separately, including their distinct sRGB variants.
    /// This does not imply render-target or mipmap-generation support.
    pub fn supports(&self, format: TextureFormat) -> bool {
        self.gpu.supports_sampling(assets::format(format))
    }
    /// Compression is an asset choice. Never reinterpret compressed bytes as
    /// RGBA. The fallback producer runs only for an unsupported descriptor.
    pub fn texture(
        &mut self,
        desc: TextureDescriptor,
        pixels: Vec<u8>,
        rgba: impl FnOnce() -> Vec<u8>,
    ) -> Result<TextureId, ResourceError> {
        let supported = self
            .gpu
            .supports_texture(assets::sampled(desc, desc.format.srgb()));
        self.textures
            .create_with_fallback(desc, pixels, supported, rgba)
    }
    /// Change the sampler bound to an existing camera output, preserving its
    /// generation and all attachments. New generations start with Linear.
    /// Only shader sampling operations (not explicit texel loads) use the filter.
    pub fn set_target_sampler(
        &mut self,
        camera_id: u64,
        filter: SamplerFilter,
    ) -> Result<(), Error> {
        self.pool.set_sampler(self.gpu, camera_id, filter)
    }
    /// Release textures no longer registered by the caller, without waiting
    /// for new submissions. In-flight ownership stays with the backend.
    pub fn collect_unused(&mut self) {
        self.assets.reset(self.gpu, &self.textures);
    }
    /// Whether the attachment is still addressable (not merely awaiting a fence).
    pub fn has_target(&self, camera: u64) -> bool {
        self.pool.get(camera).is_some()
    }
    pub fn has_buffer(&self, id: BufferId) -> bool {
        self.assets.buffers.contains_key(&id)
    }
    pub fn release_target(&mut self, camera: u64) {
        self.pool.retire(camera, self.gpu.stats().submitted);
        self.assets.release_stream(self.gpu, camera);
    }
    /// Release both storage and the generation guard for an externally
    /// versioned camera. The owner must never reuse an (id, generation)
    /// pair, including after a failed draw or while captures are pending.
    pub fn retire_camera(&mut self, camera: u64) {
        self.release_target(camera);
        self.pool.forget(camera);
    }
    /// Update fences and retire attachments without mapping any downloads.
    pub fn poll_gpu(&mut self, r: &mut RenderReceipt, wait: bool) -> Result<(), Error> {
        if r.owner != self.queue.owner {
            return Err(Error::Graphics("foreign render receipt"));
        }
        let done = self.gpu.completed(wait)?;
        self.pool.collect(self.gpu, done);
        self.pool.stats(r);
        self.assets.stats(r);
        r.gpu_completed = r.submission != 0 && done >= r.submission;
        Ok(())
    }
    /// Advance this receipt, not another frame's capture count. A cancelled
    /// capture never maps its staging allocation, even after the fence fires.
    pub fn poll(&mut self, r: &mut RenderReceipt, wait: bool) -> Result<(), Error> {
        self.poll_gpu(r, wait)?;
        if r.gpu_completed {
            self.reads.finish(
                self.gpu,
                &mut self.captures,
                &self.pool,
                &self.assets,
                r,
                wait,
            )?;
        }
        Ok(())
    }
    /// Mapping may still be pending after the submission fence has fired.
    pub fn captures_pending(&self) -> bool {
        self.reads.pending()
    }
    pub fn reserve_offscreen(&mut self) -> Option<SubmissionToken> {
        self.queue.reserve()
    }
}
impl<G: GpuDevice> Drop for Submitter<'_, '_, G> {
    fn drop(&mut self) {
        let _ = self.gpu.completed(true);
        self.reads.release(self.gpu);
        self.pool.release(self.gpu);
        self.assets.release(self.gpu);
        self.programs.release(self.gpu);
        if let Some(id) = self.store.id {
            let _ = self.gpu.release_custom_pipeline(id);
        }
    }
}

#[cfg(test)]
mod tests;
