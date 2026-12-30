use super::{Brand, Buffer, Frame, GraphicsPipeline, Sampler, Texture2D, ffi};
use crate::graphics::{
    BufferKind, LoadOp, Rect, Scissor, Viewport,
    state::{Image, draw_range},
};
use crate::native::Command;
use crate::sdl::checked;
use crate::{Element, Error, Kind, Layout, Stage};
use std::ptr::{self, NonNull};

/// Stage inputs in the exact order of `Layout::bindings()`.
pub enum Input<'a, 'id> {
    Sampled(&'a Texture2D<'id>, &'a Sampler<'id>),
    ReadTexture(&'a Texture2D<'id>),
    ReadBuffer(&'a Buffer<'id>),
    Uniform(&'a [Element]),
}

pub struct Draw<'a, 'id> {
    pub pipeline: &'a GraphicsPipeline<'id>,
    pub vertices: Option<&'a Buffer<'id>>,
    pub vertex: &'a [Input<'a, 'id>],
    pub fragment: &'a [Input<'a, 'id>],
}

/// Cannot be retained after the callback. End runs before submit or cancel,
/// including unwind through user code.
///
/// ```compile_fail,E0521
/// use pipit_sdl::{Error, graphics::*};
/// fn keep<'d>(f: &mut Frame<'_, 'd>, t: &mut Texture2D<'d>) -> Result<(), Error> {
///     let mut saved = None;
///     f.pass(t, LoadOp::Load, |p| { saved = Some(p); Ok(()) })?;
///     saved.unwrap().scissor(Rect::full([1,1]))
/// }
/// ```
pub struct RenderPass<'a, 'id> {
    raw: NonNull<ffi::RenderPass>,
    cmd: &'a mut Command,
    target: &'a Image,
    failed: bool,
    _brand: Brand<'id>,
}

impl<'id> Frame<'_, 'id> {
    pub fn pass(
        &mut self,
        target: &mut Texture2D<'id>,
        load: LoadOp,
        record: impl FnOnce(&mut RenderPass<'_, 'id>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| {
            target.image.target(load)?;
            let clear = match &load {
                LoadOp::Clear(c) => c.as_ptr(),
                LoadOp::Load => ptr::null(),
            };
            let (cmd, journal) = tx.command_with_journal()?;
            // SAFETY: unique live command and target. Non-null clear pointer
            // is a borrowed RGBA array copied synchronously by the bridge.
            let raw = checked(
                unsafe {
                    ffi::pipit_begin(
                        cmd.0.as_ptr(),
                        target.handle.raw(),
                        clear,
                        ptr::null_mut(),
                        ptr::null_mut(),
                        ptr::null(),
                    )
                },
                "begin color pass",
            )?;
            let mut pass = RenderPass {
                raw,
                cmd,
                target: &target.image,
                failed: false,
                _brand: self.brand,
            };
            // A successful begin may clear the target even if the callback
            // fails. Install the pass guard before recording that write.
            journal.record(&pass.target.contents, 0);
            record(&mut pass)?;
            if pass.failed {
                return Err(Error::Graphics("aborted pass"));
            }
            Ok(())
        })
    }
}

impl Drop for RenderPass<'_, '_> {
    fn drop(&mut self) {
        // SAFETY: exactly one end before command submission/cancellation.
        unsafe { ffi::SDL_EndGPURenderPass(self.raw.as_ptr()) }
    }
}

impl<'id> RenderPass<'_, 'id> {
    pub fn viewport(&mut self, viewport: Viewport) -> Result<(), Error> {
        self.region(viewport, true)
    }
    pub fn scissor(&mut self, scissor: Scissor) -> Result<(), Error> {
        self.region(scissor, false)
    }

    fn region(&mut self, rect: Rect, viewport: bool) -> Result<(), Error> {
        rect.validate(self.target.size)
            .inspect_err(|_| self.failed = true)?;
        // SAFETY: nonempty, fits extent and SDL's integer representation.
        unsafe { ffi::pipit_region(self.raw.as_ptr(), rect, viewport) };
        Ok(())
    }

    pub fn draw_primitives(
        &mut self,
        count: u32,
        instances: u32,
        first: u32,
        draw: &Draw<'_, 'id>,
    ) -> Result<(), Error> {
        self.draw(count, instances, first, None, draw)
    }

    pub fn draw_indexed(
        &mut self,
        count: u32,
        instances: u32,
        first: u32,
        indices: &Buffer<'id>,
        draw: &Draw<'_, 'id>,
    ) -> Result<(), Error> {
        self.draw(count, instances, first, Some(indices), draw)
    }

    fn draw(
        &mut self,
        count: u32,
        instances: u32,
        first: u32,
        indices: Option<&Buffer<'id>>,
        draw: &Draw<'_, 'id>,
    ) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Graphics("aborted pass"));
        }
        self.failed = true;
        let end = draw_range(count, instances, first, indices.map(|b| &b.stream))?;
        let stride = draw.pipeline.stride;
        if let Some(vertices) = draw.vertices {
            vertices.stream.check(BufferKind::Vertex, stride)?;
            if end > vertices.stream.bytes / stride {
                return Err(Error::Graphics("vertex range exceeds capacity"));
            }
        } else if stride != 0 {
            return Err(Error::Graphics("missing vertex stream"));
        }
        let [vertex, fragment] = &draw.pipeline.layouts;
        self.validate(vertex, draw.vertex)?;
        self.validate(fragment, draw.fragment)?;
        let buffer = |b: &Buffer<'id>| b.handle.raw();
        // SAFETY: all borrowed resources belong to this device. Layout,
        // initialization, target aliasing and stream ranges checked above.
        unsafe {
            ffi::SDL_BindGPUGraphicsPipeline(self.raw.as_ptr(), draw.pipeline.handle.raw());
            self.bind(vertex, draw.vertex);
            self.bind(fragment, draw.fragment);
            ffi::pipit_draw(
                self.raw.as_ptr(),
                &ffi::Streams {
                    vertex: draw.vertices.map_or(ptr::null_mut(), buffer),
                    index: indices.map_or(ptr::null_mut(), buffer),
                    index_width: indices
                        .and_then(|b| b.stream.kind.index_format())
                        .map_or(0, |i| i.width()),
                    ..Default::default()
                },
                count,
                instances,
                first,
            );
        }
        self.failed = false;
        Ok(())
    }

    fn validate(&self, layout: &Layout, inputs: &[Input<'_, 'id>]) -> Result<(), Error> {
        if inputs.len() != layout.bindings().len() {
            return Err(Error::Graphics("incorrect input count"));
        }
        for (b, input) in layout.bindings().iter().zip(inputs) {
            match (b.kind, input) {
                (Kind::Sampler, Input::Sampled(t, _)) => self.target.read_from(&t.image, true)?,
                (Kind::ReadTexture, Input::ReadTexture(t)) => {
                    self.target.read_from(&t.image, false)?
                }
                (Kind::ReadBuffer, Input::ReadBuffer(buffer)) => {
                    buffer.stream.check(BufferKind::Storage, b.bytes)?;
                }
                (Kind::Uniform, Input::Uniform(data)) if size_of_val(*data) == b.bytes as usize => {
                }
                _ => return Err(Error::Graphics("binding kind or size mismatch")),
            }
        }
        Ok(())
    }

    // SAFETY: call only after validate for this pass and pipeline.
    unsafe fn bind(&self, layout: &Layout, inputs: &[Input<'_, 'id>]) {
        let vertex = layout.stage() == Stage::Vertex;
        let pass = self.raw.as_ptr();
        let push = if vertex {
            ffi::SDL_PushGPUVertexUniformData
        } else {
            ffi::SDL_PushGPUFragmentUniformData
        };
        for (b, input) in layout.bindings().iter().zip(inputs) {
            // SAFETY: slot belongs to this kind. Push copies data immediately.
            unsafe {
                match input {
                    Input::Sampled(t, s) => ffi::pipit_bind_texture(
                        pass,
                        vertex,
                        b.slot,
                        t.handle.raw(),
                        s.handle.raw(),
                    ),
                    Input::ReadTexture(t) => ffi::pipit_bind_texture(
                        pass,
                        vertex,
                        b.slot,
                        t.handle.raw(),
                        ptr::null_mut(),
                    ),
                    Input::ReadBuffer(buf) => {
                        ffi::pipit_bind_buffer(pass, vertex, b.slot, buf.handle.raw())
                    }
                    Input::Uniform(data) => {
                        push(self.cmd.0.as_ptr(), b.slot, data.as_ptr().cast(), b.bytes)
                    }
                }
            }
        }
    }
}
