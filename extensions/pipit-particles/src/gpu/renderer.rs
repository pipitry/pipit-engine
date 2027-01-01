use super::*;
// Renderer::record indexes this table by the native instance blend tag.
const WARMUP: [Blend; 4] = [
    Blend::Premultiplied,
    Blend::Add,
    Blend::Subtract,
    Blend::Multiply,
];

impl Shaders<'_> {
    /// Reserve `capacity` instances, upload straight RGBA8 atlases in slot
    /// order, and keep all pipeline handles alive for the frame loop.
    pub fn with_renderer<R, G: GpuDevice>(
        &self,
        gpu: &mut G,
        textures: &[ParticleTexture],
        capacity: usize,
        run: impl FnOnce(&mut G, &mut Renderer<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.with_owned_renderer(gpu, textures, capacity, |gpu, mut renderer| {
            run(gpu, &mut renderer)
        })
    }

    pub(crate) fn with_owned_renderer<R, G: GpuDevice>(
        &self,
        gpu: &mut G,
        textures: &[ParticleTexture],
        capacity: usize,
        run: impl FnOnce(&mut G, Renderer<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        if textures.is_empty() || !(1..=MAX_PARTICLES as usize).contains(&capacity) {
            return Err(Error::InvalidLimits);
        }
        let bytes = capacity * size_of::<ParticleGpuInstance>();
        let program = self.program();
        program.select(gpu.formats())?;
        let buffer = gpu.gpu_buffer(BufferKind::Storage, bytes as u32)?;
        let mut atlases = Vec::with_capacity(textures.len());
        let mut pipelines = Vec::with_capacity(WARMUP.len());
        let mut sampler = None;
        let result = (|| {
            for blend in WARMUP {
                let pipeline = gpu.custom_pipeline(
                    &program,
                    PipelineDesc {
                        blend,
                        ..Default::default()
                    },
                )?;
                pipelines.push((pipeline, blend));
            }
            let filter = gpu.gpu_sampler(Filter::Linear, AddressMode::ClampToEdge)?;
            sampler = Some(filter);
            for image in textures {
                let id = gpu.gpu_texture(TextureDesc {
                    size: [image.width, image.height],
                    // The fragment shader performs the transfer function itself.
                    format: TextureFormat::Rgba8Unorm,
                    usage: TextureUsage::Sampled,
                    samples: SampleCount::One,
                })?;
                atlases.push(id);
                let _ = gpu.frame(|f| f.write_texture(id, &image.rgba))?;
            }
            run(
                gpu,
                Renderer {
                    owner: gpu.identity(),
                    program: &program,
                    pipelines: &pipelines,
                    atlases: &atlases,
                    sampler: filter,
                    buffer,
                    mirror: vec![0; bytes],
                    valid: false,
                },
            )
        })();
        gpu.release_buffer(buffer)?;
        if let Some(id) = sampler {
            gpu.release_sampler(id)?;
        }
        for atlas in atlases {
            gpu.release_texture(atlas)?;
        }
        for (pipe, _) in pipelines {
            gpu.release_custom_pipeline(pipe)?;
        }
        result
    }
}

#[derive(Clone, Copy)]
pub struct View {
    pub size: [u32; 2],
    pub targets: RenderTargets,
    /// XY scale, then XY translation.
    pub world_to_clip: [f32; 4],
}

pub struct Renderer<'p> {
    owner: DeviceId,
    program: &'p Program<'p>,
    pipelines: &'p [(CustomPipelineId<'p>, Blend)],
    atlases: &'p [GpuTextureId],
    sampler: GpuSamplerId,
    buffer: GpuBufferId,
    mirror: Vec<u8>,
    valid: bool,
}

fn validate(frame: &ParticleFrame<'_>, capacity: usize, slots: usize) -> Result<(), Error> {
    if frame.instances.len() > capacity {
        return Err(Error::InvalidLimits);
    }
    let mut first = 0;
    for batch in frame.batches {
        if batch.instances.start != first
            || batch.instances.is_empty()
            || batch.texture_slot as usize >= slots
            || !batch.basis.into_iter().all(f32::is_finite)
        {
            return Err(Error::Graphics("invalid particle run"));
        }
        first = batch.instances.end;
    }
    if first as usize != frame.instances.len() {
        return Err(Error::Graphics(
            "particle ranges do not cover live instances",
        ));
    }
    Ok(())
}

impl Renderer<'_> {
    /// Empty frames are idle (no clear). The emission dirty bit is not a GPU
    /// acknowledgement: compare the live prefix to the last successful upload.
    pub fn submit(
        &mut self,
        gpu: &mut impl GpuDevice,
        frame: &ParticleFrame<'_>,
        view: View,
    ) -> Result<Receipt, Error> {
        self.owner.check(gpu)?;
        validate(
            frame,
            self.mirror.len() / size_of::<ParticleGpuInstance>(),
            self.atlases.len(),
        )?;
        if frame.instances.is_empty() {
            return Ok(Receipt::Idle);
        }
        if !view.world_to_clip.into_iter().all(f32::is_finite) {
            return Err(Error::Graphics("invalid projection"));
        }
        let data = frame.bytes();
        let upload = !self.valid || self.mirror[..data.len()] != *data;
        let length = if self.valid {
            data.len()
        } else {
            self.mirror.len()
        };
        if upload {
            self.valid = false;
            self.mirror[..data.len()].copy_from_slice(data);
        }
        let receipt = gpu.frame(|f| {
            if upload {
                f.write_buffer(self.buffer, 0, &self.mirror[..length])?;
            }
            self.record(f, frame, view)
        })?;
        self.valid = true;
        Ok(receipt)
    }

    fn record(
        &self,
        f: &mut impl GpuFrame,
        frame: &ParticleFrame<'_>,
        mut view: View,
    ) -> Result<(), Error> {
        for batch in frame.batches {
            let (pipeline, blend) = self.pipelines[batch.blend as usize];
            let uniform = batch.vertex_uniform(view.world_to_clip);
            let stream =
                DrawStream::procedural(6, batch.instances.len() as u32, Rect::full(view.size));
            let texture = self.atlases[batch.texture_slot as usize].key();
            let pass = CustomDrawPass {
                program: self.program,
                size: view.size,
                blend,
                draws: &[stream],
                vertex: &[
                    bind(Resource::ReadBuffer(self.buffer.range())),
                    bind(Resource::Uniform(bytemuck::bytes_of(&uniform))),
                ],
                fragment: &[bind(Resource::Sampled {
                    texture,
                    sampler: self.sampler.key(),
                })],
            };
            f.custom_pass(pipeline, view.targets, &pass)?;
            view.targets.load = LoadOp::Load;
        }
        Ok(())
    }
}

fn bind(resource: Resource<'_>) -> DrawBinding<'_> {
    DrawBinding { slot: 0, resource }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BlendMode, ParticleBatch};
    use bytemuck::Zeroable;

    #[test]
    fn warmup_reserves_the_correct_pipeline_for_every_batch_tag() {
        assert_eq!(WARMUP.len(), 4);
        for (tag, expected) in [
            (BlendMode::Normal, Blend::Premultiplied),
            (BlendMode::Add, Blend::Add),
            (BlendMode::Subtract, Blend::Subtract),
            (BlendMode::Multiply, Blend::Multiply),
        ] {
            assert_eq!(WARMUP[tag as usize], expected);
        }
    }

    #[test]
    fn reject_unbound_slots_and_invalid_live_ranges_before_upload() {
        let instances = [ParticleGpuInstance::zeroed(); 2];
        let batch = ParticleBatch {
            instances: 0..2,
            texture_slot: 1,
            blend: BlendMode::Normal,
            basis: [1., 0., 0., 1.],
        };
        let check = |range, capacity, slots| {
            validate(
                &ParticleFrame {
                    instances: &instances,
                    batches: &[ParticleBatch {
                        instances: range,
                        ..batch.clone()
                    }],
                    dirty: false,
                    evaluated: 0,
                },
                capacity,
                slots,
            )
        };
        assert!(check(0..2, 2, 2).is_ok());
        for (range, capacity, slots) in [
            (0..2, 1, 2),
            (0..2, 2, 1),
            (1..2, 2, 2),
            (0..0, 2, 2),
            (0..3, 2, 2),
            (0..1, 2, 2),
        ] {
            assert!(check(range, capacity, slots).is_err());
        }
    }
}
