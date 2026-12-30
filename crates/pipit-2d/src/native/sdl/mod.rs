//! SDL3 device session. PSHD selection and pipeline creation are cached, never
//! repeated for a previously used raster key. Camera and texture lifetimes
//! are independent; only an explicit Capture command schedules a download.
use super::{resources::*, *};
use pipit_sdl::{
    Error, Resource,
    graphics::{self as g, GraphicsDevice as Gpu},
};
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

pub struct Submitter<'g, 'id, 'p> {
    queue: SubmissionQueue,
    gpu: &'g mut Gpu<'id>,
    programs: Programs<'p>,
    store: Store<'p>,
    assets: Assets,
    pool: Pool,
    reads: Readbacks,
    pub textures: TextureRegistry,
    pub captures: CaptureQueue,
}

impl<'g, 'id, 'p> Submitter<'g, 'id, 'p> {
    /// Key zero is reserved for the native quad program.
    pub fn new(
        gpu: &'g mut Gpu<'id>,
        quad: &'p g::Program<'p>,
        store: &'p g::Program<'p>,
    ) -> Result<Self, Error> {
        let queue =
            SubmissionQueue::new().ok_or(Error::Graphics("submitter identities exhausted"))?;
        let mut programs = Programs::default();
        programs.add(0, quad, &[], &[], gpu.format())?;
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
            .add(key, program, attributes, instance, self.gpu.format())
    }
    pub fn kernel(
        &mut self,
        key: u32,
        program: &pipit_sdl::ComputeKernel<'_>,
    ) -> Result<(), Error> {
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
    /// RGBA. The fallback producer runs only for an unsupported format.
    pub fn texture(
        &mut self,
        desc: TextureDescriptor,
        pixels: Vec<u8>,
        rgba: impl FnOnce() -> Vec<u8>,
    ) -> Result<TextureId, ResourceError> {
        let supported = self.supports(desc.format);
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
            self.reads
                .finish(self.gpu, &mut self.captures, &self.pool, &self.assets, r)?;
        }
        Ok(())
    }
    /// Commands describe one camera or upload/capture-only work. Poll the
    /// resulting receipt to consume its downloads. Present is always last.
    pub fn submit(
        &mut self,
        commands: &[FrameCommand<'_>],
        window: Option<&mut g::ClaimedWindow<'_, 'id>>,
    ) -> Result<RenderReceipt, Error> {
        let token = self.reserve().ok_or(INVALID)?;
        self.submit_reserved(token, commands, window)
    }
    pub fn submit_reserved(
        &mut self,
        token: SubmissionToken,
        commands: &[FrameCommand<'_>],
        window: Option<&mut g::ClaimedWindow<'_, 'id>>,
    ) -> Result<RenderReceipt, Error> {
        self.execute(token, commands, window, None, None)
    }
    /// Clear and draw a logical view directly into a different attachment.
    /// Reject an active source. Only the destination is addressable for sampling. The
    /// submission receipt and instance stream still belong to the drawn view.
    pub fn submit_into(
        &mut self,
        token: SubmissionToken,
        commands: &[FrameCommand<'_>],
        destination: (u64, u64),
    ) -> Result<RenderReceipt, Error> {
        self.execute(token, commands, None, None, Some(destination))
    }
    /// A single target with one scissor per custom draw, in paint order.
    /// Quad segments keep their own orthographic projections and batch clips.
    pub fn submit_clipped(
        &mut self,
        commands: &[FrameCommand<'_>],
        clips: &[Scissor],
    ) -> Result<RenderReceipt, Error> {
        let token = self.reserve().ok_or(INVALID)?;
        self.execute(token, commands, None, Some(clips), None)
    }
    fn execute(
        &mut self,
        token: SubmissionToken,
        commands: &[FrameCommand<'_>],
        window: Option<&mut g::ClaimedWindow<'_, 'id>>,
        clips: Option<&[Scissor]>,
        destination: Option<(u64, u64)>,
    ) -> Result<RenderReceipt, Error> {
        let id = self.queue.claim(token).ok_or(INVALID)?;
        let mut plan = Plan::parse(commands, &self.captures, window.is_some(), clips)?;
        if let Some(destination) = destination {
            if plan
                .view
                .is_some_and(|view| self.has_target(view.camera_id))
            {
                return Err(Error::Graphics(
                    "redirect source still has an active attachment",
                ));
            }
            plan.redirect(destination, commands)?;
        }
        let before = self.stats().submitted;
        let done = self.gpu.completed(false)?;
        self.pool.collect(self.gpu, done);
        self.assets.reset(self.gpu, &self.textures);
        let mut r = RenderReceipt {
            owner: self.queue.owner,
            ..Default::default()
        };
        if let Err(error) = self.record(commands, &plan, &mut r, clips, window) {
            self.assets.rollback(self.gpu, &plan, &r);
            self.reads.rollback(self.gpu);
            self.pool.rollback(self.gpu);
            return Err(error);
        }
        self.pool.commit(before);
        self.assets.finish(self.gpu, &mut self.textures, &plan, &r);
        r.camera_id = plan.view.map(|v| v.camera_id);
        r.view_submitted = plan.view.is_some();
        let after = self.stats().submitted;
        if after > before {
            r.submission = after;
            r.submitted = true;
            if let Some(view) = plan.view {
                r.bind_view(id, view);
            }
        }
        self.reads.commit(&mut self.captures, r.submission);
        self.pool.stats(&mut r);
        self.assets.stats(&mut r);
        Ok(r)
    }

    fn record(
        &mut self,
        commands: &[FrameCommand<'_>],
        plan: &Plan,
        r: &mut RenderReceipt,
        clips: Option<&[Scissor]>,
        window: Option<&mut g::ClaimedWindow<'_, 'id>>,
    ) -> Result<(), Error> {
        use FrameCommand::*;
        let mut clips = clips.unwrap_or_default().iter();
        if let Some(view) = plan.view {
            self.pool.stage(self.gpu, plan.attachment(view))?;
            plan.gather(commands, &mut self.assets.quads);
            self.assets.prepare_instances(self.gpu, view.camera_id)?;
        }
        for &cmd in commands {
            match cmd {
                UploadTexture(id) => self.assets.prepare(self.gpu, &mut self.textures, id)?,
                Quads { scene, textures } => {
                    for b in scene.batches {
                        self.programs
                            .prepare(self.gpu, plan.view.ok_or(INVALID)?, 0, b.blend)?;
                        if let ImageSource::Texture(id) =
                            *textures.get(b.texture_slot as usize).ok_or(UNKNOWN)?
                        {
                            self.assets.prepare(self.gpu, &mut self.textures, id)?;
                        }
                    }
                }
                Mesh(MeshDraw { material, .. }) | Custom { material, .. } => {
                    self.programs.prepare(
                        self.gpu,
                        plan.view.ok_or(INVALID)?,
                        material.shader,
                        material.blend,
                    )?;
                    for binding in material.vertex.iter().chain(material.fragment) {
                        self.prepare_sample(*binding)?;
                    }
                }
                Compute { bindings, .. } => {
                    for &b in bindings {
                        self.prepare_sample(b)?;
                    }
                }
                Capture(id) => {
                    self.reads
                        .prepare(self.gpu, &self.captures, &self.pool, &self.assets, id)?
                }
                Present(id) => {
                    let t = self.pool.get(id).ok_or(UNKNOWN)?;
                    if t.view.key.format != TextureFormat::Rgba8Unorm {
                        return Err(INVALID);
                    }
                }
                _ => (),
            }
        }
        let record = |frame: &mut g::Frame<'_, 'id>| {
            self.assets.upload(frame, &self.textures, r)?;
            let quads = if plan.instances > 0 {
                Some(
                    self.assets
                        .instances(frame, plan.view.ok_or(INVALID)?.camera_id, r)?,
                )
            } else {
                None
            };
            let mut encoder = Encoder {
                quads,
                base: 0,
                pool: &self.pool,
                assets: &self.assets,
                programs: &self.programs,
                receipt: r,
            };
            let mut pass = None;
            for &cmd in commands {
                match cmd {
                    UploadBuffer { id, offset, data } => {
                        frame.write_buffer(self.assets.buffer(id)?, offset, data)?;
                        encoder.receipt.uploaded_buffers += 1;
                    }
                    Compute {
                        kernel,
                        groups,
                        bindings,
                    } => encoder.compute(frame, kernel, groups, bindings)?,
                    Begin(view) => {
                        let camera = plan.attachment(view).camera_id;
                        pass = Some(Pass {
                            view,
                            target: self.pool.get(camera).ok_or(UNKNOWN)?,
                            drawn: false,
                        })
                    }
                    Quads { scene, textures } => {
                        encoder.quads(frame, pass.as_mut().ok_or(INVALID)?, scene, textures)?
                    }
                    Mesh(mesh) => {
                        let p = pass.as_mut().ok_or(INVALID)?;
                        let stream = encoder.mesh(p.view, mesh)?;
                        encoder.draw(frame, p, mesh.material, stream)?;
                    }
                    Custom {
                        material,
                        vertices,
                        instances,
                    } => {
                        let p = pass.as_mut().ok_or(INVALID)?;
                        let stream = g::DrawStream::procedural(
                            vertices,
                            instances,
                            rect(
                                clips
                                    .next()
                                    .copied()
                                    .unwrap_or_else(|| p.view.camera.scissor()),
                            ),
                        );
                        encoder.draw(frame, p, material, stream)?;
                    }
                    Resolve => pass.take().ok_or(INVALID)?.finish(frame, &self.store)?,
                    _ => (),
                }
            }
            self.reads.encode(frame)
        };
        if let (Some(camera), Some(window)) = (plan.present, window) {
            let t = self.pool.get(camera).ok_or(UNKNOWN)?;
            match self.gpu.frame_and_present(window, t.output(), record)? {
                Ok(presented) => r.presented = presented,
                Err(_) => r.presentation_failed = true,
            }
        } else {
            let _ = self.gpu.frame(record)?;
        }
        Ok(())
    }
    fn prepare_sample(&mut self, b: Binding<'_>) -> Result<(), Error> {
        if let Binding::Sampled(_, ImageSource::Texture(id)) = b {
            self.assets.prepare(self.gpu, &mut self.textures, id)?;
        }
        Ok(())
    }
}
impl ReserveSubmission for Submitter<'_, '_, '_> {
    fn reserve(&mut self) -> Option<SubmissionToken> {
        self.queue.reserve()
    }
}
impl Drop for Submitter<'_, '_, '_> {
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

#[derive(Default)]
struct Plan {
    view: Option<View>,
    instances: u32,
    present: Option<u64>,
    destination: Option<(u64, u64)>,
}
impl Plan {
    fn redirect(
        &mut self,
        destination: (u64, u64),
        commands: &[FrameCommand],
    ) -> Result<(), Error> {
        let view = self.view.ok_or(INVALID)?;
        if view.camera.load() == LoadOp::Load
            || view.camera_id == destination.0
            || commands
                .iter()
                .any(|c| matches!(c, FrameCommand::Capture(_) | FrameCommand::Present(_)))
        {
            return Err(INVALID);
        }
        self.destination = Some(destination);
        Ok(())
    }
    fn attachment(&self, view: View) -> View {
        match self.destination {
            Some((camera_id, generation)) => View {
                camera_id,
                generation,
                ..view
            },
            None => view,
        }
    }
    fn gather(&self, commands: &[FrameCommand<'_>], stream: &mut Vec<QuadInstance>) {
        stream.clear();
        stream.reserve(self.instances as usize);
        for cmd in commands {
            if let FrameCommand::Quads { scene, .. } = cmd {
                stream.extend_from_slice(scene.instances);
            }
        }
    }
    fn parse(
        commands: &[FrameCommand<'_>],
        queue: &CaptureQueue,
        window: bool,
        clips: Option<&[Scissor]>,
    ) -> Result<Self, Error> {
        let mut custom = 0;
        use FrameCommand::*;
        let mut plan = Self::default();
        let mut queued = queue.queued();
        let (mut open, mut tail) = (false, false);
        for &cmd in commands {
            if plan.present.is_some() {
                return Err(INVALID);
            }
            match cmd {
                UploadTexture(_) | UploadBuffer { .. } | Compute { .. } if !open && !tail => (),
                Begin(view) if !open && !tail => {
                    plan.view = Some(view);
                    open = true;
                }
                Quads { scene, .. } if open => {
                    let view = plan.view.ok_or(INVALID)?;
                    if view.key.projection != Projection::Ortho
                        || if clips.is_some() {
                            scene.camera.target() != view.camera.target()
                        } else {
                            scene.camera != view.camera
                        }
                    {
                        return Err(INVALID);
                    }
                    let mut next = 0u32;
                    for b in scene.batches {
                        if b.first_instance != next || b.count == 0 {
                            return Err(INVALID);
                        }
                        next = next.checked_add(b.count).ok_or(INVALID)?;
                    }
                    if next as usize != scene.instances.len() {
                        return Err(INVALID);
                    }
                    plan.instances = plan
                        .instances
                        .checked_add(next)
                        .filter(|&n| n <= u32::MAX / size_of::<QuadInstance>() as u32)
                        .ok_or(INVALID)?;
                }
                Mesh(MeshDraw { material, .. }) if open && material.shader != 0 => {}
                Custom { material, .. } if open && material.shader != 0 => {
                    if let Some(clips) = clips {
                        let clip = *clips.get(custom).ok_or(INVALID)?;
                        plan.view
                            .ok_or(INVALID)?
                            .camera
                            .with_scissor(clip)
                            .ok_or(INVALID)?;
                        custom += 1;
                    }
                }
                Resolve if open => {
                    open = false;
                    tail = true;
                }
                Capture(id) if !open && queued.next() == Some(id) => tail = true,
                Present(id) if !open && window => plan.present = Some(id),
                _ => return Err(INVALID),
            }
        }
        if open || clips.is_some_and(|c| c.len() != custom) {
            return Err(INVALID);
        }
        Ok(plan)
    }
}

#[cfg(test)]
mod tests;
