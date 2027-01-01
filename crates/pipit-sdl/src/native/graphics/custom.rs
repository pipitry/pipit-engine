//! Registered triangle pipelines, with no package selection in the frame loop.
use super::{
    Attribute, Blend, BufferKind, DepthTest, Frame, GpuTextureId, GraphicsDevice, GraphicsPipeline,
    PipelineDesc, Program, SampleCount, TextureDesc, TextureFormat, TextureUsage, ffi,
    table::{Resources, Surface},
};
use crate::graphics::{CustomDrawPass, DepthLoad, DrawStream, LoadOp, Rect};
use crate::sdl::checked;
use crate::{BufferRange, Error};
use std::ptr::{self, NonNull};

use pipit_gpu::{CustomPipelineId, RenderTargets, backend::Attachments};

pub(super) struct Custom<'id> {
    pipeline: GraphicsPipeline<'id>,
    instance_stride: u32,
    blend: Blend,
    color: TextureFormat,
    samples: SampleCount,
    depth: bool,
}

impl GraphicsDevice<'_> {
    pub fn custom_pipeline<'p>(
        &mut self,
        program: &'p Program<'p>,
        desc: PipelineDesc<'_>,
    ) -> Result<CustomPipelineId<'p>, Error> {
        let pipeline = self.create_graphics(program, desc)?;
        self.resources.custom.insert_custom(
            Custom {
                pipeline,
                instance_stride: Attribute::stride(desc.instance)?,
                blend: desc.blend,
                color: desc.color,
                samples: desc.samples,
                depth: desc.depth != DepthTest::Disabled,
            },
            program,
        )
    }

    pub fn release_custom_pipeline(&mut self, id: CustomPipelineId<'_>) -> Result<(), Error> {
        self.resources.custom.release(id.key())
    }
}

pub(super) struct OpenPass {
    targets: RenderTargets,
    guard: Active,
    pipeline: Option<u32>,
    viewport: Option<Rect>,
    scissor: Option<Rect>,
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
            let state = resources.custom.get(id.key())?;
            if !id.matches(pass.program) || state.blend != pass.blend {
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
            let attachments = resources.textures.attachments(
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
                let guard = begin(&attachments, cmd, &targets)?;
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
                if active.pipeline != Some(id.key()) {
                    ffi::SDL_BindGPUGraphicsPipeline(raw, state.pipeline.handle.raw());
                    active.pipeline = Some(id.key());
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

fn begin(
    attachments: &Attachments<'_, super::Owned<ffi::Texture>>,
    cmd: *mut ffi::Command,
    targets: &RenderTargets,
) -> Result<Active, Error> {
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
            raw(attachments.color),
            clear,
            attachments.resolve.map_or(ptr::null_mut(), raw),
            attachments.depth.map_or(ptr::null_mut(), raw),
            z,
        )
    };
    checked(raw, "begin custom render pass").map(Active)
}

impl Resources<'_> {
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
                    .textures
                    .attachments(color, targets.depth.is_some(), targets)?;
            let _pass = begin(&attachments, tx.command()?.0.as_ptr(), &targets)?;
            attachments.record(tx.journal());
            Ok(())
        })
    }
}
