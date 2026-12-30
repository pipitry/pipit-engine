//! Registered triangle pipelines, with no package selection in the frame loop.
use super::{
    Attribute, Blend, BufferKind, DepthTest, Frame, GpuTextureId, GraphicsDevice, GraphicsPipeline,
    PipelineDesc, Program, SampleCount, TextureDesc, TextureFormat, TextureUsage, ffi,
    table::{Resources, Surface},
};
use crate::graphics::{CustomDrawPass, DepthLoad, DrawStream, LoadOp, Rect, Viewport};
use crate::sdl::checked;
use crate::{BufferRange, Error};
use std::ptr::{self, NonNull};

/// Retains an immutable borrow of the registered program so pointer equality
/// cannot be fooled by a different package occupying the same address later.
#[derive(Clone, Copy)]
pub struct CustomPipelineId<'p> {
    key: u32,
    program: &'p Program<'p>,
}

pub(super) struct Custom<'id> {
    pipeline: GraphicsPipeline<'id>,
    instance_stride: u32,
    blend: Blend,
    color: TextureFormat,
    samples: SampleCount,
    depth: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct RenderTargets {
    pub color: GpuTextureId,
    pub load: LoadOp,
    /// Required for Four, forbidden for One. Both color images are stored.
    pub resolve: Option<GpuTextureId>,
    pub depth: Option<(GpuTextureId, DepthLoad)>,
    pub viewport: Option<Viewport>,
}

impl RenderTargets {
    pub fn new(color: GpuTextureId, load: LoadOp) -> Self {
        Self {
            color,
            load,
            resolve: None,
            depth: None,
            viewport: None,
        }
    }
}

impl GraphicsDevice<'_> {
    pub fn custom_pipeline<'p>(
        &mut self,
        program: &'p Program<'p>,
        desc: PipelineDesc<'_>,
    ) -> Result<CustomPipelineId<'p>, Error> {
        let pipeline = self.create_graphics(program, desc)?;
        let key = self.resources.custom.insert(Custom {
            pipeline,
            instance_stride: Attribute::stride(desc.instance)?,
            blend: desc.blend,
            color: desc.color,
            samples: desc.samples,
            depth: desc.depth != DepthTest::Disabled,
        })?;
        Ok(CustomPipelineId { key, program })
    }

    pub fn release_custom_pipeline(&mut self, id: CustomPipelineId<'_>) -> Result<(), Error> {
        self.resources.custom.release(id.key)
    }
}

pub(super) struct OpenPass {
    targets: RenderTargets,
    guard: Active,
    pipeline: Option<u32>,
    viewport: Option<Rect>,
    scissor: Option<Rect>,
}

impl RenderTargets {
    // A viewport/scissor or PSO change is not an attachment boundary.
    fn continues(self, previous: Self) -> bool {
        self.load == LoadOp::Load
            && self.color == previous.color
            && self.resolve == previous.resolve
            && self.depth.map(|d| d.0) == previous.depth.map(|d| d.0)
            && self.depth.is_none_or(|(_, load)| load == DepthLoad::Load)
    }
}

struct Active(NonNull<ffi::RenderPass>);
impl Drop for Active {
    fn drop(&mut self) {
        // SAFETY: end once, including during unwinding.
        unsafe { ffi::SDL_EndGPURenderPass(self.0.as_ptr()) }
    }
}

impl Frame<'_, '_> {
    pub fn custom_pass(
        &mut self,
        id: CustomPipelineId<'_>,
        targets: RenderTargets,
        pass: &CustomDrawPass<'_>,
    ) -> Result<(), Error> {
        self.copy = None;
        let resources = self.resources;
        self.tx.step(|tx| {
            let state = resources.custom.get(id.key)?;
            if !ptr::eq(pass.program, id.program) || state.blend != pass.blend {
                return Err(Error::Graphics(
                    "draw program or blend differs from pipeline",
                ));
            }
            let targets_in_use = [
                targets.color.key(),
                targets.resolve.map_or(0, GpuTextureId::key),
                targets.depth.map_or(0, |(id, _)| id.key()),
            ];
            let [v, f] = &state.pipeline.layouts;
            let vertex = resources.slots(v, pass.vertex, &targets_in_use, None)?;
            let fragment = resources.slots(f, pass.fragment, &targets_in_use, None)?;
            let viewport = targets.viewport.unwrap_or(Rect::full(pass.size));
            viewport.validate(pass.size)?;
            let attachments = resources.attachments(
                TextureDesc {
                    size: pass.size,
                    format: state.color,
                    samples: state.samples,
                    usage: TextureUsage::Color,
                },
                state.depth,
                targets,
            )?;
            // Preflight even the last draw before beginning a pass that can
            // clear or resolve attachments. No unbounded scratch list.
            let mut validated = None;
            for draw in pass.draws {
                draw.validate(pass.size)?;
                validated = Some(resources.streams(state, draw)?);
            }
            let cmd = tx.command()?.0.as_ptr();
            if !self
                .active
                .as_ref()
                .is_some_and(|p| targets.continues(p.targets))
            {
                self.active = None;
                let guard = attachments.begin(cmd, &targets)?;
                attachments.record(tx.journal());
                self.active = Some(OpenPass {
                    targets,
                    guard,
                    pipeline: None,
                    viewport: None,
                    scissor: None,
                });
            }
            let active = self
                .active
                .as_mut()
                .ok_or(Error::Graphics("missing pass"))?;
            let raw = active.guard.0.as_ptr();
            // SAFETY: registered pipeline and targets match, input pointers
            // belong to the frame. SDL copies uniform data during the call.
            unsafe {
                if active.pipeline != Some(id.key) {
                    ffi::SDL_BindGPUGraphicsPipeline(raw, state.pipeline.handle.raw());
                    active.pipeline = Some(id.key);
                }
                if active.viewport != Some(viewport) {
                    ffi::pipit_region(raw, viewport, true);
                    active.viewport = Some(viewport);
                }
                ffi::pipit_inputs(cmd, raw, true, &vertex);
                ffi::pipit_inputs(cmd, raw, false, &fragment);
            }
            for (i, draw) in pass.draws.iter().enumerate() {
                // Only attachment contents changed; the table and all stream
                // inputs are pinned for this frame. Reconstruct one at a time.
                let (streams, count, first) = if i + 1 == pass.draws.len() {
                    validated
                        .take()
                        .ok_or(Error::Graphics("missing validated draw"))?
                } else {
                    resources.streams(state, draw)?
                };
                // SAFETY: exact typed ranges and initialized data, pass guard
                // ends before any cancellation, no resource release in frame.
                unsafe {
                    if active.scissor != Some(draw.scissor) {
                        ffi::pipit_region(raw, draw.scissor, false);
                        active.scissor = Some(draw.scissor);
                    }
                    ffi::pipit_draw(raw, &streams, count, draw.instance_count, first);
                }
            }
            Ok(())
        })
    }
}

struct Attachments<'a> {
    color: &'a Surface,
    resolve: Option<&'a Surface>,
    depth: Option<&'a Surface>,
}

impl Attachments<'_> {
    fn record(&self, journal: &mut crate::graphics::state::Journal) {
        for image in [Some(self.color), self.resolve, self.depth]
            .into_iter()
            .flatten()
        {
            journal.record(&image.contents, 0);
        }
    }
    fn begin(&self, cmd: *mut ffi::Command, targets: &RenderTargets) -> Result<Active, Error> {
        let clear = match &targets.load {
            LoadOp::Clear(rgba) => rgba.as_ptr(),
            LoadOp::Load => ptr::null(),
        };
        let z = match &targets.depth {
            Some((_, DepthLoad::Clear(z))) => ptr::from_ref(z),
            _ => ptr::null(),
        };
        let raw = |image: &Surface| image.handle.raw();
        // SAFETY: validated non-aliased attachments, matching sample counts;
        // clear values borrowed only until the bridge copies them.
        let raw = unsafe {
            ffi::pipit_begin(
                cmd,
                raw(self.color),
                clear,
                self.resolve.map_or(ptr::null_mut(), raw),
                self.depth.map_or(ptr::null_mut(), raw),
                z,
            )
        };
        checked(raw, "begin custom render pass").map(Active)
    }
}

impl Resources<'_> {
    fn attachments(
        &self,
        color: TextureDesc,
        depth_enabled: bool,
        targets: RenderTargets,
    ) -> Result<Attachments<'_>, Error> {
        let invalid = Error::Graphics("invalid color, resolve or depth attachment");
        if color.usage != TextureUsage::Color
            || depth_enabled != targets.depth.is_some()
            || (color.samples == SampleCount::Four) != targets.resolve.is_some()
        {
            return Err(invalid);
        }
        let attach = |id: GpuTextureId, expected, load| {
            let t = self.textures.get(id.key())?;
            if t.desc != expected {
                return Err(Error::Graphics("attachment descriptor mismatch"));
            }
            if load {
                t.contents.value()?;
            }
            Ok(t)
        };
        if let LoadOp::Clear(c) = targets.load
            && !c.into_iter().all(f32::is_finite)
        {
            return Err(invalid);
        }
        let mut out = Attachments {
            color: attach(targets.color, color, targets.load == LoadOp::Load)?,
            resolve: None,
            depth: None,
        };
        if let Some(id) = targets.resolve {
            out.resolve = Some(attach(
                id,
                TextureDesc {
                    samples: SampleCount::One,
                    ..color
                },
                false,
            )?);
        }
        if let Some((id, op)) = targets.depth {
            if let DepthLoad::Clear(z) = op
                && !(0.0..=1.0).contains(&z)
            {
                return Err(invalid);
            }
            let depth = TextureDesc {
                format: TextureFormat::Depth32Float,
                usage: TextureUsage::Depth,
                ..color
            };
            out.depth = Some(attach(id, depth, op == DepthLoad::Load)?);
        }
        Ok(out)
    }

    fn vertex(&self, range: BufferRange) -> Result<*mut ffi::Buffer, Error> {
        let buffer = self.buffer(range)?;
        buffer.stream.check(BufferKind::Vertex, 4)?;
        Ok(buffer.handle.raw())
    }

    fn streams(
        &self,
        state: &Custom<'_>,
        draw: &DrawStream<'_>,
    ) -> Result<(ffi::Streams, u32, u32), Error> {
        if (draw.vertex_stride, draw.instance_stride)
            != (state.pipeline.stride, state.instance_stride)
        {
            return Err(Error::Graphics("stream strides differ from pipeline"));
        }
        let mut streams = ffi::Streams::default();
        if draw.vertex_stride != 0 {
            streams.vertex = self.vertex(draw.vertices)?;
            streams.vertex_offset = draw.vertices.offset;
        }
        if let Some(range) = draw.instances {
            streams.instance = self.vertex(range)?;
            streams.instance_offset = range.offset;
        }
        let vertices = draw.vertex_count()?;
        let Some(indices) = draw.indices else {
            return Ok((streams, vertices, 0));
        };
        let range = indices
            .buffer_range()
            .ok_or(Error::Graphics("device draws require named indices"))?;
        let buffer = self.buffer(range)?;
        let width = indices.index_format().width();
        if buffer.stream.kind.index_format() != Some(indices.index_format()) {
            return Err(Error::Graphics("index format mismatch"));
        }
        // Do not trust the host mirror alone. A stale or forged slice cannot
        // bypass the upper bound from the last actual (journaled) upload.
        if buffer.stream.contents.value()? >= vertices {
            return Err(Error::Graphics("device index exceeds vertex range"));
        }
        streams.index = buffer.handle.raw();
        streams.index_width = width;
        Ok((streams, range.bytes / width, range.offset / width))
    }
}

impl Frame<'_, '_> {
    /// Encode a clear-only view (including depth and resolve), or validate Load.
    pub fn attachment_pass(&mut self, targets: RenderTargets) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| {
            let color = self.resources.textures.get(targets.color.key())?.desc;
            let attachments =
                self.resources
                    .attachments(color, targets.depth.is_some(), targets)?;
            let _pass = attachments.begin(tx.command()?.0.as_ptr(), &targets)?;
            attachments.record(tx.journal());
            Ok(())
        })
    }
}
