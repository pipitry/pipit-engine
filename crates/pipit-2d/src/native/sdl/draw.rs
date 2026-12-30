use super::*;
use pipit_sdl::{ComputeBinding, ComputeDispatch};
use pool::{Raster, Target};

type Stage<'a> = [ComputeBinding<'a>; 52];
const EMPTY: Stage<'static> = [ComputeBinding {
    slot: 0,
    resource: Resource::Uniform(&[]),
}; 52];

fn blend(mode: BlendMode) -> g::Blend {
    match mode {
        BlendMode::Opaque => g::Blend::Opaque,
        BlendMode::Premultiplied => g::Blend::Premultiplied,
        BlendMode::Straight => g::Blend::Straight,
        BlendMode::Add => g::Blend::Add,
        BlendMode::Subtract => g::Blend::Subtract,
        BlendMode::Multiply => g::Blend::Multiply,
    }
}
struct Pipeline<'p> {
    raster: Raster,
    blend: g::Blend,
    id: g::CustomPipelineId<'p>,
}
struct Shader<'p> {
    program: &'p g::Program<'p>,
    stages: [g::pshd::Payload<'p>; 2],
    canonical: u32,
    attributes: &'p [g::Attribute],
    instance: &'p [g::Attribute],
    variants: Vec<Pipeline<'p>>,
}
impl Shader<'_> {
    fn variant(&self, raster: Raster, blend: g::Blend) -> Option<g::CustomPipelineId<'_>> {
        self.variants
            .iter()
            .find(|p| p.raster == raster && p.blend == blend)
            .map(|p| p.id)
    }
}
#[derive(Default)]
pub(super) struct Programs<'p> {
    shaders: HashMap<u32, Shader<'p>>,
    pub kernels: HashMap<u32, g::ComputePipelineId>,
}
impl<'p> Programs<'p> {
    pub fn add(
        &mut self,
        key: u32,
        program: &'p g::Program<'p>,
        attributes: &'p [g::Attribute],
        instance: &'p [g::Attribute],
        format: g::pshd::Format,
    ) -> Result<(), Error> {
        if self.shaders.contains_key(&key) {
            return Err(Error::Graphics("duplicate shader key"));
        }
        // Compare the actual backend entry points and code once at registration.
        // Repackaging the same pair or creating another raster variant is not
        // evidence of a different program. Registrations are immutable per queue.
        let stages = program.select(&[format])?;
        let canonical = self
            .shaders
            .values()
            .find(|s| s.stages == stages)
            .map_or(key, |s| s.canonical);
        self.shaders.insert(
            key,
            Shader {
                program,
                stages,
                canonical,
                attributes,
                instance,
                variants: Vec::new(),
            },
        );
        Ok(())
    }
    pub fn prepare(
        &mut self,
        gpu: &mut Gpu<'_>,
        view: View,
        key: u32,
        mode: BlendMode,
    ) -> Result<(), Error> {
        let shader = self.shaders.get_mut(&key).ok_or(UNKNOWN)?;
        let raster = Raster::new(view.key);
        let blend = blend(mode);
        if shader.variant(raster, blend).is_none() {
            let depth = if raster.depth {
                g::DepthTest::GreaterEqual {
                    depth_write: mode == BlendMode::Opaque,
                }
            } else {
                g::DepthTest::Disabled
            };
            let id = gpu.custom_pipeline(
                shader.program,
                g::PipelineDesc {
                    vertex: shader.attributes,
                    instance: shader.instance,
                    blend,
                    color: raster.color,
                    samples: raster.samples,
                    depth,
                },
            )?;
            shader.variants.push(Pipeline { raster, blend, id });
        }
        Ok(())
    }
    pub fn release(&mut self, gpu: &mut Gpu<'_>) {
        for (_, s) in self.shaders.drain() {
            for p in s.variants {
                let _ = gpu.release_custom_pipeline(p.id);
            }
        }
        for (_, k) in self.kernels.drain() {
            let _ = gpu.release_compute_pipeline(k);
        }
    }
}

pub(super) struct Encoder<'a, 'p> {
    pub quads: Option<g::GpuBufferId>,
    pub base: u32,
    pub assets: &'a Assets,
    pub pool: &'a Pool,
    pub programs: &'a Programs<'p>,
    pub receipt: &'a mut RenderReceipt,
}
impl Encoder<'_, '_> {
    fn bindings<'a, 'b>(
        &self,
        input: &[Binding<'a>],
        projection: Option<&'a [[f32; 4]; 4]>,
        out: &'b mut Stage<'a>,
    ) -> Result<&'b [ComputeBinding<'a>], Error> {
        let out = out.get_mut(..input.len()).ok_or(Error::InvalidLimits)?;
        for (&value, dst) in input.iter().zip(&mut *out) {
            let (slot, resource) = match value {
                Binding::Uniform(slot, data) => (slot, Resource::Uniform(data)),
                Binding::Projection(slot) => (
                    slot,
                    Resource::Uniform(bytemuck::bytes_of(projection.ok_or(INVALID)?)),
                ),
                Binding::Storage(slot, id) => {
                    (slot, Resource::ReadBuffer(self.assets.buffer(id)?.range()))
                }
                Binding::WriteStorage(slot, id) => {
                    (slot, Resource::WriteBuffer(self.assets.buffer(id)?.range()))
                }
                Binding::Sampled(slot, source) => (slot, self.assets.sample(self.pool, source)?),
            };
            *dst = ComputeBinding { slot, resource };
        }
        Ok(out)
    }
    pub fn compute(
        &self,
        frame: &mut g::Frame<'_, '_>,
        key: u32,
        groups: [u32; 3],
        input: &[Binding<'_>],
    ) -> Result<(), Error> {
        let id = *self.programs.kernels.get(&key).ok_or(UNKNOWN)?;
        let mut scratch = EMPTY;
        frame.dispatch(
            id,
            &ComputeDispatch {
                groups,
                bindings: self.bindings(input, None, &mut scratch)?,
            },
        )
    }
    pub fn mesh<'a>(&self, view: View, mesh: MeshDraw<'a>) -> Result<g::DrawStream<'a>, Error> {
        let shader = self
            .programs
            .shaders
            .get(&mesh.material.shader)
            .ok_or(UNKNOWN)?;
        let (bytes, format) = match mesh.mirror {
            Indices::U16(data) => (bytemuck::cast_slice(data), g::IndexFormat::U16),
            Indices::U32(data) => (bytemuck::cast_slice(data), g::IndexFormat::U32),
        };
        let indices = self.assets.buffer(mesh.indices)?.range();
        let instance_stride = g::Attribute::stride(shader.instance)?;
        let instances = mesh
            .instance_buffer
            .map(|(id, first)| {
                let mut r = self.assets.buffer(id)?.range();
                r.offset = first.checked_mul(instance_stride).ok_or(INVALID)?;
                r.bytes = r.capacity.checked_sub(r.offset).ok_or(INVALID)?;
                Ok::<_, Error>(r)
            })
            .transpose()?;
        Ok(g::DrawStream {
            vertices: self.assets.buffer(mesh.vertices)?.range(),
            vertex_stride: g::Attribute::stride(shader.attributes)?,
            indices: Some(g::IndexStream::from_buffer(bytes, indices, format)?),
            instances,
            instance_stride,
            instance_count: mesh.instances,
            scissor: rect(view.camera.scissor()),
        })
    }
    pub fn draw(
        &mut self,
        frame: &mut g::Frame<'_, '_>,
        pass: &mut Pass<'_>,
        material: Material<'_>,
        draw: g::DrawStream<'_>,
    ) -> Result<(), Error> {
        let projection = pass
            .view
            .key
            .projection
            .matrix(&pass.view.camera)
            .ok_or(INVALID)?;
        let mut v = EMPTY;
        let mut f = EMPTY;
        let vertex = self.bindings(material.vertex, Some(&projection), &mut v)?;
        let fragment = self.bindings(material.fragment, None, &mut f)?;
        let shader = self.programs.shaders.get(&material.shader).ok_or(UNKNOWN)?;
        pass.issue(
            frame,
            shader,
            g::CustomDrawPass {
                program: shader.program,
                vertex,
                fragment,
                blend: blend(material.blend),
                size: pass.view.camera.target(),
                draws: &[draw],
            },
            pass.view.camera.viewport(),
        )?;
        self.receipt
            .record_program(material.shader, shader.canonical, draw.instance_count);
        Ok(())
    }
    pub fn quads(
        &mut self,
        frame: &mut g::Frame<'_, '_>,
        pass: &mut Pass<'_>,
        scene: &PreparedScene<'_>,
        textures: &[ImageSource],
    ) -> Result<(), Error> {
        if scene.instances.is_empty() {
            return Ok(());
        }
        let buffer = self.quads.ok_or(UNKNOWN)?;
        let base = self.base;
        self.base += scene.instances.len() as u32;
        let shader = self.programs.shaders.get(&0).ok_or(UNKNOWN)?;
        for b in scene.batches {
            let source = *textures.get(b.texture_slot as usize).ok_or(UNKNOWN)?;
            let mut u = b.uniform(&scene.camera);
            u.first_instance += base;
            u.reserved = [
                pass.view.key.quad_mode(self.pool.image_sample(source)?),
                u32::from(b.blend == BlendMode::Straight),
            ];
            let vertex = [
                ComputeBinding {
                    slot: 0,
                    resource: Resource::ReadBuffer(buffer.range()),
                },
                ComputeBinding {
                    slot: 0,
                    resource: Resource::Uniform(bytemuck::bytes_of(&u)),
                },
            ];
            let fragment = [ComputeBinding {
                slot: 0,
                resource: self.assets.sample(self.pool, source)?,
            }];
            pass.issue(
                frame,
                shader,
                g::CustomDrawPass {
                    program: shader.program,
                    vertex: &vertex,
                    fragment: &fragment,
                    blend: blend(b.blend),
                    size: scene.camera.target(),
                    draws: &[g::DrawStream::procedural(6, b.count, rect(b.scissor))],
                },
                b.viewport,
            )?;
            self.receipt.record_draw(0, b.count);
        }
        Ok(())
    }
}

pub(super) struct Pass<'a> {
    pub view: View,
    pub target: &'a Target,
    pub drawn: bool,
}
impl Pass<'_> {
    fn issue(
        &mut self,
        frame: &mut g::Frame<'_, '_>,
        shader: &Shader<'_>,
        pass: g::CustomDrawPass<'_>,
        viewport: Rect,
    ) -> Result<(), Error> {
        let load = if self.drawn {
            LoadOp::Load
        } else {
            self.view.camera.load()
        };
        let pipe = shader
            .variant(Raster::new(self.view.key), pass.blend)
            .ok_or(UNKNOWN)?;
        frame.custom_pass(pipe, self.target.pass(load, viewport), &pass)?;
        self.drawn = true;
        Ok(())
    }
    pub fn finish(self, frame: &mut g::Frame<'_, '_>, store: &Store<'_>) -> Result<(), Error> {
        if !self.drawn {
            frame.attachment_pass(
                self.target
                    .pass(self.view.camera.load(), self.view.camera.viewport()),
            )?;
        }
        self.target.store(frame, store)
    }
}
