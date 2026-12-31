use super::*;
#[derive(Default)]
pub(crate) struct Mipmaps(Vec<(TextureFormat, w::RenderPipeline)>);
impl Mipmaps {
    pub fn encode(
        &mut self,
        gpu: &Native,
        encoder: &mut w::CommandEncoder,
        texture: &w::Texture,
        format: TextureFormat,
    ) -> Result<u64, Error> {
        if !self.0.iter().any(|p| p.0 == format) {
            let pipeline = gpu.scoped("create mipmap pipeline", || {
                let module = gpu.device.create_shader_module(w::ShaderModuleDescriptor {
                    label: Some("mipmap"),
                    source: w::ShaderSource::Wgsl(include_str!("shaders/mipmap.wgsl").into()),
                });
                gpu.device
                    .create_render_pipeline(&w::RenderPipelineDescriptor {
                        label: Some("mipmap"),
                        layout: None,
                        vertex: w::VertexState {
                            module: &module,
                            entry_point: Some("vertex"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        fragment: Some(w::FragmentState {
                            module: &module,
                            entry_point: Some("fragment"),
                            compilation_options: Default::default(),
                            targets: &[Some(w::ColorTargetState {
                                format: pixel(format),
                                blend: None,
                                write_mask: w::ColorWrites::ALL,
                            })],
                        }),
                        primitive: Default::default(),
                        depth_stencil: None,
                        multisample: Default::default(),
                        multiview_mask: None,
                        cache: None,
                    })
            })?;
            self.0.push((format, pipeline));
        }
        let pipeline = &self
            .0
            .iter()
            .find(|p| p.0 == format)
            .ok_or(Error::Graphics("missing mipmap pipeline"))?
            .1;
        let sampler = gpu.device.create_sampler(&w::SamplerDescriptor {
            min_filter: w::FilterMode::Linear,
            mag_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        for level in 1..texture.mip_level_count() {
            let view = |level| {
                texture.create_view(&w::TextureViewDescriptor {
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            };
            let source = view(level - 1);
            let target = view(level);
            let group = gpu.device.create_bind_group(&w::BindGroupDescriptor {
                label: Some("mipmap"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: w::BindingResource::TextureView(&source),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: w::BindingResource::Sampler(&sampler),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("mipmap"),
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::TRANSPARENT),
                        store: w::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        Ok((texture.mip_level_count() - 1).into())
    }
}
