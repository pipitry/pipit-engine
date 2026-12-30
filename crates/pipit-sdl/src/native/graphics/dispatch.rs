//! Lower borrowed PSHD bindings once per pass, never once per invocation.
use super::{
    BufferKind, Frame, GraphicsDevice, Owned, SampleCount, TextureFormat, TextureUsage,
    check_uniforms, ffi, table::Resources,
};
use crate::graphics::state::Contents;
use crate::sdl::success;
use crate::{ComputeBinding, ComputeDispatch, ComputeKernel, Error, Kind, Layout, Resource};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComputePipelineId(u32);

/// Host ABI for a typed storage image. `slot` is local to `Kind::WriteTexture`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteTextureFormat {
    pub slot: u32,
    pub format: TextureFormat,
}

type Formats = [Option<TextureFormat>; 8];

fn write_formats(layout: &Layout, declarations: &[WriteTextureFormat]) -> Result<Formats, Error> {
    // PSHD guarantees dense, zero-based slots within each kind.
    let count = layout.count(Kind::WriteTexture);
    let mut formats = [None; 8];
    for &WriteTextureFormat { slot, format } in declarations {
        if slot >= count {
            return Err(Error::Shader("unknown write texture slot"));
        }
        if !format.supports_storage() {
            return Err(Error::Shader("unsupported write texture format"));
        }
        if formats[slot as usize].replace(format).is_some() {
            return Err(Error::Shader("duplicate write texture slot"));
        }
    }
    if declarations.len() != count as usize {
        return Err(Error::Shader("missing write texture format"));
    }
    Ok(formats)
}

#[test]
fn only_write_texture_slots_accept_declarations() {
    use crate::{Binding, Stage};
    let mut bindings = vec![Binding {
        kind: Kind::ReadTexture,
        slot: 0,
        bytes: 0,
    }];
    let mut declarations = Vec::new();
    for slot in 0..=8 {
        let layout = Layout::new(Stage::Compute, [1; 3], bindings.clone()).unwrap();
        let formats = write_formats(&layout, &declarations).unwrap();
        assert_eq!(formats.iter().flatten().count(), slot as usize);
        let write = WriteTextureFormat {
            slot,
            format: TextureFormat::R8Unorm,
        };
        declarations.push(write);
        assert!(write_formats(&layout, &declarations).is_err());
        bindings.push(Binding {
            kind: Kind::WriteTexture,
            slot,
            bytes: 0,
        });
    }
}

pub(super) struct Compute {
    handle: Owned<ffi::Pipeline>,
    layout: Layout,
    formats: Formats,
}

// Each kind has its own dense PSHD slot space. Graphics stages never
// receive a write set, and do not have to allocate one on the stack.
pub(super) struct PendingWrites<'a> {
    formats: &'a Formats,
    images: [Option<&'a Contents>; 8],
    buffers: [Option<&'a Contents>; 8],
}

impl GraphicsDevice<'_> {
    /// Register once; the device retains the native pipeline and independent
    /// layout until release. PSHD does not encode image formats: supply the
    /// shader's exact format once per write slot, or `&[]` for no image writes.
    pub fn compute_pipeline(
        &mut self,
        kernel: &ComputeKernel<'_>,
        writes: &[WriteTextureFormat],
    ) -> Result<ComputePipelineId, Error> {
        let layout = kernel.layout();
        let formats = write_formats(layout, writes)?;
        check_uniforms(layout)?;
        let payload = kernel.select(&[self.format])?;
        let handle = self.queue.backend.pipeline(payload, layout)?;
        let key = self.resources.compute.insert(Compute {
            handle,
            layout: layout.clone(),
            formats,
        })?;
        Ok(ComputePipelineId(key))
    }

    pub fn release_compute_pipeline(&mut self, id: ComputePipelineId) -> Result<(), Error> {
        self.resources.compute.release(id.0)
    }
}

impl Frame<'_, '_> {
    /// One compute pass per dispatch provides a pass boundary for consumers.
    /// A first writer must define all elements used by subsequent commands.
    pub fn dispatch(
        &mut self,
        id: ComputePipelineId,
        dispatch: &ComputeDispatch<'_>,
    ) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| {
            let kernel = self.resources.compute.get(id.0)?;
            dispatch.validate_grid(&kernel.layout)?;
            let mut writes = PendingWrites {
                formats: &kernel.formats,
                images: [None; 8],
                buffers: [None; 8],
            };
            let slots =
                self.resources
                    .slots(&kernel.layout, dispatch.bindings, &[], Some(&mut writes))?;
            let cmd = tx.command()?;
            // SAFETY: all pointers are live for this call, counts and literal
            // group grid checked. The bridge ends the pass before returning.
            success(
                unsafe {
                    ffi::pipit_dispatch(
                        cmd.0.as_ptr(),
                        kernel.handle.raw(),
                        &slots,
                        dispatch.groups.as_ptr(),
                    )
                },
                "begin compute pass",
            )?;
            for contents in writes.images.into_iter().chain(writes.buffers).flatten() {
                tx.journal().record(contents, 0);
            }
            Ok(())
        })
    }
}

impl Resources<'_> {
    // The resulting pointers may only be consumed while self and the inputs
    // are borrowed. Validate slot kinds and lengths before forming pointers.
    pub(super) fn slots<'r>(
        &'r self,
        layout: &Layout,
        bindings: &[ComputeBinding<'_>],
        targets: &[u32],
        mut writes: Option<&mut PendingWrites<'r>>,
    ) -> Result<ffi::Bindings, Error> {
        use Resource::*;
        crate::compute::check_bindings(layout, bindings)?;
        let mut out = ffi::Bindings::default();
        for (abi, bound) in layout.bindings().iter().zip(bindings) {
            let i = abi.slot as usize;
            out.counts[abi.kind as usize - 1] += 1;
            match bound.resource {
                Uniform(data) => {
                    out.uniforms[i] = data.as_ptr();
                    out.sizes[i] = abi.bytes;
                }
                ReadBuffer(range) | WriteBuffer(range) => {
                    let buffer = self.buffer(range)?;
                    if range.offset != 0 || range.bytes != range.capacity {
                        return Err(Error::Graphics(
                            "SDL storage bindings require a whole buffer at offset zero",
                        ));
                    }
                    if buffer.stream.kind != BufferKind::Storage {
                        return Err(Error::Graphics("expected storage buffer"));
                    }
                    if matches!(bound.resource, ReadBuffer(_)) {
                        buffer.stream.contents.value()?;
                        out.buffers[i] = buffer.handle.raw();
                    } else {
                        let pending = writes
                            .as_mut()
                            .ok_or(Error::Shader("graphics cannot write storage"))?;
                        pending.buffers[i] = Some(&buffer.stream.contents);
                        out.write_buffers[i] = buffer.handle.raw();
                    }
                }
                Sampled { texture: key, .. } | ReadTexture(key) | WriteTexture(key) => {
                    let image = self.textures.get(key)?;
                    if targets.contains(&key) {
                        return Err(Error::Graphics("attachment feedback loop"));
                    }
                    if let Sampled { sampler, .. } = bound.resource {
                        if image.desc.samples != SampleCount::One
                            || !matches!(
                                image.desc.usage,
                                TextureUsage::Sampled
                                    | TextureUsage::Color
                                    | TextureUsage::Mipmapped
                            )
                        {
                            return Err(Error::Graphics("expected sampleable texture"));
                        }
                        image.contents.value()?;
                        out.sampled[i] = image.handle.raw();
                        out.samplers[i] = self.samplers.get(sampler)?.handle.raw();
                    } else if image.desc.usage != TextureUsage::Storage {
                        return Err(Error::Graphics("expected storage texture"));
                    } else if matches!(bound.resource, ReadTexture(_)) {
                        image.contents.value()?;
                        out.textures[i] = image.handle.raw();
                    } else {
                        let pending = writes
                            .as_mut()
                            .ok_or(Error::Shader("graphics cannot write storage"))?;
                        if pending.formats[i] != Some(image.desc.format) {
                            return Err(Error::Graphics("write texture format mismatch"));
                        }
                        pending.images[i] = Some(&image.contents);
                        out.write_textures[i] = image.handle.raw();
                    }
                }
            }
        }
        Ok(out)
    }
}
