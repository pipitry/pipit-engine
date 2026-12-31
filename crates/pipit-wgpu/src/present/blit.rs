use super::*;

pub(super) struct Blit {
    pub format: w::TextureFormat,
    pipeline: w::RenderPipeline,
    sampler: w::Sampler,
}
impl Blit {
    pub fn new(gpu: &Native, format: w::TextureFormat) -> Result<Self, Error> {
        gpu.scoped("create SDR blit", || {
            let module = gpu.device.create_shader_module(w::ShaderModuleDescriptor {
                label: Some("present"),
                source: w::ShaderSource::Wgsl(include_str!("../shaders/blit.wgsl").into()),
            });
            let pipeline = gpu
                .device
                .create_render_pipeline(&w::RenderPipelineDescriptor {
                    label: Some("present"),
                    layout: None,
                    vertex: w::VertexState {
                        module: &module,
                        entry_point: Some("vertex"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(w::FragmentState {
                        module: &module,
                        entry_point: Some(if format.has_srgb_suffix() {
                            "srgb"
                        } else {
                            "direct"
                        }),
                        compilation_options: Default::default(),
                        targets: &[Some(w::ColorTargetState {
                            format,
                            blend: None,
                            write_mask: w::ColorWrites::ALL,
                        })],
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                });
            let sampler = gpu.device.create_sampler(&w::SamplerDescriptor {
                min_filter: w::FilterMode::Linear,
                mag_filter: w::FilterMode::Linear,
                ..Default::default()
            });
            Self {
                format,
                pipeline,
                sampler,
            }
        })
    }
    pub fn bind(&self, gpu: &Native, source: &w::TextureView) -> Result<w::BindGroup, Error> {
        gpu.scoped("bind presentation source", || {
            gpu.device.create_bind_group(&w::BindGroupDescriptor {
                label: Some("present"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: w::BindingResource::TextureView(source),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: w::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        })
    }
    pub fn encode(
        &self,
        gpu: &Native,
        group: &w::BindGroup,
        texture: &w::Texture,
    ) -> Result<w::CommandBuffer, Error> {
        gpu.scoped("encode presentation", || {
            let view = texture.create_view(&Default::default());
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::BLACK),
                        store: w::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
            drop(pass);
            encoder.finish()
        })
    }
}
