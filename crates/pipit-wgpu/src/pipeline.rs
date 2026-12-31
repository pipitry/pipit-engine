use super::*;

pub(crate) struct Graphics {
    pub pipeline: w::RenderPipeline,
    pub groups: Groups,
    pub strides: [u32; 2],
    pub blend: Blend,
    pub color: TextureFormat,
    pub samples: SampleCount,
    pub depth: bool,
    pub format: Format,
}
pub(crate) struct Compute {
    pub pipeline: w::ComputePipeline,
    pub groups: Groups,
    pub layout: Layout,
    pub formats: Formats,
    pub format: Format,
}

pub(crate) fn blend(mode: Blend) -> Option<w::BlendState> {
    use w::{BlendFactor::*, BlendOperation::*};
    let component = |src_factor, dst_factor, operation| w::BlendComponent {
        src_factor,
        dst_factor,
        operation,
    };
    let (color, alpha) = match mode {
        Blend::Opaque => return None,
        Blend::Premultiplied | Blend::Straight => (
            component(
                if mode == Blend::Straight {
                    SrcAlpha
                } else {
                    One
                },
                OneMinusSrcAlpha,
                Add,
            ),
            component(One, OneMinusSrcAlpha, Add),
        ),
        Blend::Add | Blend::Subtract => {
            let op = if mode == Blend::Add {
                Add
            } else {
                ReverseSubtract
            };
            (component(One, One, op), component(SrcAlpha, One, op))
        }
        Blend::Multiply => (component(Dst, Zero, Add), component(DstAlpha, Zero, Add)),
    };
    Some(w::BlendState { color, alpha })
}
fn attributes(stream: &[Attribute], base: usize) -> Vec<w::VertexAttribute> {
    let mut offset = 0;
    stream
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let format = match a {
                Attribute::Float2 => w::VertexFormat::Float32x2,
                Attribute::Float3 => w::VertexFormat::Float32x3,
                Attribute::Float4 => w::VertexFormat::Float32x4,
                Attribute::Unorm8x4 => w::VertexFormat::Unorm8x4,
                Attribute::Uint32 => w::VertexFormat::Uint32,
            };
            let entry = w::VertexAttribute {
                format,
                offset,
                shader_location: (base + i) as u32,
            };
            offset += format.size();
            entry
        })
        .collect()
}
impl Native {
    pub fn graphics(
        &self,
        p: [Payload<'_>; 2],
        layouts: [&Layout; 2],
        d: PipelineDesc<'_>,
    ) -> Result<Graphics, Error> {
        let strides = [Attribute::stride(d.vertex)?, Attribute::stride(d.instance)?];
        let count = d.vertex.len() + d.instance.len();
        if count > 16
            || count > self.limits.max_vertex_attributes as usize
            || !self.supports(TextureDesc {
                size: [1, 1],
                format: d.color,
                usage: TextureUsage::Color,
                samples: d.samples,
            })
        {
            return Err(Error::InvalidLimits);
        }
        let mut entries = Default::default();
        let vertex = self.shader(p[0], layouts[0], &[None; 8], &mut entries)?;
        let fragment = self.shader(p[1], layouts[1], &[None; 8], &mut entries)?;
        let (layout, groups) = self.pipeline_layout(entries, 4)?;
        let v = attributes(d.vertex, 0);
        let i = attributes(d.instance, d.vertex.len());
        let mut buffers = Vec::new();
        for (attributes, stride, step_mode) in [
            (&v, strides[0], w::VertexStepMode::Vertex),
            (&i, strides[1], w::VertexStepMode::Instance),
        ] {
            if stride != 0 {
                buffers.push(Some(w::VertexBufferLayout {
                    array_stride: stride.into(),
                    step_mode,
                    attributes,
                }));
            }
        }
        let depth_stencil = match d.depth {
            DepthTest::Disabled => None,
            DepthTest::GreaterEqual { depth_write } => Some(w::DepthStencilState {
                format: w::TextureFormat::Depth32Float,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(w::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
        };
        let pipeline = self.scoped("create graphics pipeline", || {
            self.device
                .create_render_pipeline(&w::RenderPipelineDescriptor {
                    label: None,
                    layout: Some(&layout),
                    vertex: w::VertexState {
                        module: &vertex,
                        entry_point: Some(p[0].entry),
                        compilation_options: Default::default(),
                        buffers: &buffers,
                    },
                    primitive: w::PrimitiveState {
                        unclipped_depth: false,
                        ..Default::default()
                    },
                    depth_stencil,
                    multisample: w::MultisampleState {
                        count: d.samples as u32,
                        ..Default::default()
                    },
                    fragment: Some(w::FragmentState {
                        module: &fragment,
                        entry_point: Some(p[1].entry),
                        compilation_options: Default::default(),
                        targets: &[Some(w::ColorTargetState {
                            format: pixel(d.color),
                            blend: blend(d.blend),
                            write_mask: w::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
        })?;
        Ok(Graphics {
            pipeline,
            groups,
            strides,
            blend: d.blend,
            color: d.color,
            samples: d.samples,
            depth: d.depth != DepthTest::Disabled,
            format: p[0].format,
        })
    }
    pub fn compute(
        &self,
        p: Payload<'_>,
        abi: &Layout,
        formats: Formats,
    ) -> Result<Compute, Error> {
        let mut entries = Default::default();
        let module = self.shader(p, abi, &formats, &mut entries)?;
        let (layout, groups) = self.pipeline_layout(entries, 3)?;
        let pipeline = self.scoped("create compute pipeline", || {
            self.device
                .create_compute_pipeline(&w::ComputePipelineDescriptor {
                    label: None,
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some(p.entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
        })?;
        Ok(Compute {
            pipeline,
            groups,
            formats,
            layout: abi.clone(),
            format: p.format,
        })
    }
}

#[derive(Default)]
pub(crate) struct Pipelines {
    graphics: Vec<(GraphicsKey, Rc<Graphics>)>,
    compute: Vec<(ComputeKey, Rc<Compute>)>,
}
#[derive(PartialEq, Eq)]
struct PayloadKey {
    format: Format,
    code: Vec<u8>,
    entry: String,
    layout: Layout,
}
impl PayloadKey {
    fn new(p: Payload<'_>, layout: &Layout) -> Self {
        Self {
            format: p.format,
            code: p.code.to_vec(),
            entry: p.entry.into(),
            layout: layout.clone(),
        }
    }
}
#[derive(PartialEq, Eq)]
struct GraphicsKey {
    stages: [PayloadKey; 2],
    vertex: Vec<Attribute>,
    instance: Vec<Attribute>,
    blend: Blend,
    color: TextureFormat,
    samples: SampleCount,
    depth: DepthTest,
}
#[derive(PartialEq, Eq)]
struct ComputeKey {
    stage: PayloadKey,
    formats: Formats,
}
impl Pipelines {
    pub fn graphics(
        &mut self,
        gpu: &Native,
        p: [Payload<'_>; 2],
        layouts: [&Layout; 2],
        d: PipelineDesc<'_>,
        metrics: &mut BackendMetrics,
    ) -> Result<Rc<Graphics>, Error> {
        let key = GraphicsKey {
            stages: [
                PayloadKey::new(p[0], layouts[0]),
                PayloadKey::new(p[1], layouts[1]),
            ],
            vertex: d.vertex.into(),
            instance: d.instance.into(),
            blend: d.blend,
            color: d.color,
            samples: d.samples,
            depth: d.depth,
        };
        if let Some((_, p)) = self.graphics.iter().find(|(k, _)| *k == key) {
            metrics.pipeline_hits += 1;
            return Ok(p.clone());
        }
        let pipeline = Rc::new(gpu.graphics(p, layouts, d)?);
        if self.graphics.len() >= 64 {
            self.graphics.remove(0);
        }
        self.graphics.push((key, pipeline.clone()));
        Ok(pipeline)
    }
    pub fn compute(
        &mut self,
        gpu: &Native,
        p: Payload<'_>,
        layout: &Layout,
        formats: Formats,
        metrics: &mut BackendMetrics,
    ) -> Result<Rc<Compute>, Error> {
        let key = ComputeKey {
            stage: PayloadKey::new(p, layout),
            formats,
        };
        if let Some((_, p)) = self.compute.iter().find(|(k, _)| *k == key) {
            metrics.pipeline_hits += 1;
            return Ok(p.clone());
        }
        let pipeline = Rc::new(gpu.compute(p, layout, formats)?);
        if self.compute.len() >= 64 {
            self.compute.remove(0);
        }
        self.compute.push((key, pipeline.clone()));
        Ok(pipeline)
    }
}
