use super::*;
use binding::Bound;

pub(crate) struct Batch {
    targets: RenderTargets,
    color: w::TextureView,
    resolve: Option<w::TextureView>,
    depth: Option<w::TextureView>,
    draws: Vec<Draw>,
}
struct Draw {
    pipeline: Rc<Graphics>,
    bound: Bound,
    viewport: Rect,
    scissor: Rect,
    buffers: Vec<(w::Buffer, BufferRange)>,
    index: Option<(w::Buffer, BufferRange, w::IndexFormat)>,
    count: u32,
    instances: u32,
}
impl Batch {
    pub fn encode(&self, encoder: &mut w::CommandEncoder) {
        let color = w::RenderPassColorAttachment {
            view: &self.color,
            depth_slice: None,
            resolve_target: self.resolve.as_ref(),
            ops: w::Operations {
                load: match self.targets.load {
                    LoadOp::Load => w::LoadOp::Load,
                    LoadOp::Clear([r, g, b, a]) => w::LoadOp::Clear(w::Color {
                        r: r.into(),
                        g: g.into(),
                        b: b.into(),
                        a: a.into(),
                    }),
                },
                store: w::StoreOp::Store,
            },
        };
        let depth = self
            .depth
            .as_ref()
            .zip(self.targets.depth)
            .map(|(view, (_, op))| w::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(w::Operations {
                    load: match op {
                        DepthLoad::Load => w::LoadOp::Load,
                        DepthLoad::Clear(v) => w::LoadOp::Clear(v),
                    },
                    store: w::StoreOp::Store,
                }),
                stencil_ops: None,
            });
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            color_attachments: &[Some(color)],
            depth_stencil_attachment: depth,
            ..Default::default()
        });
        for d in &self.draws {
            pass.set_pipeline(&d.pipeline.pipeline);
            let v = d.viewport;
            pass.set_viewport(
                v.x as f32,
                v.y as f32,
                v.width as f32,
                v.height as f32,
                0.,
                1.,
            );
            let s = d.scissor;
            pass.set_scissor_rect(s.x, s.y, s.width, s.height);
            for (i, g, offsets) in &d.bound {
                pass.set_bind_group(*i, g, offsets);
            }
            for (i, (buf, r)) in d.buffers.iter().enumerate() {
                pass.set_vertex_buffer(
                    i as u32,
                    buf.slice(u64::from(r.offset)..u64::from(r.offset + r.bytes)),
                );
            }
            if let Some((buf, r, format)) = &d.index {
                pass.set_index_buffer(
                    buf.slice(u64::from(r.offset)..u64::from(r.offset + r.bytes)),
                    *format,
                );
                pass.draw_indexed(0..d.count, 0, 0..d.instances);
            } else {
                pass.draw(0..d.count, 0..d.instances);
            }
        }
    }
}
impl Frame<'_, '_> {
    pub(crate) fn attach(&mut self, targets: RenderTargets) -> Result<(), Error> {
        let batch = self.batch(targets, None)?;
        self.push_batch(batch);
        Ok(())
    }
    fn batch(
        &mut self,
        targets: RenderTargets,
        expected: Option<(TextureDesc, bool)>,
    ) -> Result<Batch, Error> {
        let images = &self.dev.resources.images;
        let desc = images.get(targets.color.key())?.desc;
        let (color, depth) = expected.unwrap_or((desc, targets.depth.is_some()));
        let a = images.attachments(color, depth, targets)?;
        if let Some(view) = targets.viewport {
            view.validate(desc.size)?;
        }
        a.record(&mut self.journal);
        Ok(Batch {
            targets,
            color: a.color.handle.view.clone(),
            resolve: a.resolve.map(|s| s.handle.view.clone()),
            depth: a.depth.map(|s| s.handle.view.clone()),
            draws: Vec::new(),
        })
    }
    fn push_batch(&mut self, mut batch: Batch) {
        if let Some(Op::Render(previous)) = self.ops.last_mut()
            && batch.targets.continues(previous.targets)
        {
            previous.draws.append(&mut batch.draws);
        } else {
            self.ops.push(Op::Render(batch));
        }
    }
    pub(crate) fn draw(
        &mut self,
        id: CustomPipelineId<'_>,
        targets: RenderTargets,
        pass: &CustomDrawPass<'_>,
    ) -> Result<(), Error> {
        let p = self.dev.resources.custom.get(id.key())?.clone();
        if !id.matches(pass.program) || pass.blend != p.blend {
            return Err(Error::Graphics("program or blend differs from pipeline"));
        }
        pass.validate(self.dev.formats())?;
        let active = [
            targets.color.key(),
            targets.resolve.map_or(0, GpuTextureId::key),
            targets.depth.map_or(0, |(i, _)| i.key()),
        ];
        let v = self.bindings(
            &p.groups,
            pass.program.vertex.layout,
            pass.vertex,
            &active,
            &[None; 8],
        )?;
        let f = self.bindings(
            &p.groups,
            pass.program.fragment.layout,
            pass.fragment,
            &active,
            &[None; 8],
        )?;
        let mut batch = self.batch(
            targets,
            Some((
                TextureDesc {
                    size: pass.size,
                    format: p.color,
                    samples: p.samples,
                    usage: TextureUsage::Color,
                },
                p.depth,
            )),
        )?;
        let viewport = targets.viewport.unwrap_or(Rect::full(pass.size));
        viewport.validate(pass.size)?;
        for draw in pass.draws {
            if [draw.vertex_stride, draw.instance_stride] != p.strides {
                return Err(Error::Graphics("stream stride differs from pipeline"));
            }
            let mut buffers = Vec::new();
            for range in [
                (draw.vertex_stride != 0).then_some(draw.vertices),
                draw.instances,
            ]
            .into_iter()
            .flatten()
            {
                let b = self.dev.resources.buffer(range)?;
                b.stream.check(BufferKind::Vertex, 4)?;
                buffers.push((b.raw.clone(), range));
            }
            let count = draw.vertex_count()?;
            let (index, count) = if let Some(i) = draw.indices {
                let (buf, range) = if let Some(r) = i.buffer_range() {
                    let b = self.dev.resources.buffer(r)?;
                    if b.stream.kind.index_format() != Some(i.index_format())
                        || b.stream.contents.value()? >= count
                    {
                        return Err(Error::Graphics("invalid device index stream"));
                    }
                    (b.raw.clone(), r)
                } else {
                    let data = i.bytes();
                    let location =
                        self.charge(data.len(), (data.len() as u64).next_multiple_of(4))?;
                    let raw = self.dev.gpu.buffer(
                        (data.len() as u64).next_multiple_of(4),
                        w::BufferUsages::INDEX | w::BufferUsages::COPY_DST,
                        false,
                    )?;
                    self.ops.push(Op::Copy(Copy::Buffer {
                        dst: raw.clone(),
                        offset: 0,
                        location,
                        data: transfer::padded(data),
                    }));
                    (
                        raw,
                        BufferRange {
                            buffer: 0,
                            capacity: data.len() as u32,
                            offset: 0,
                            bytes: data.len() as u32,
                        },
                    )
                };
                (
                    Some((
                        buf,
                        range,
                        if i.index_format() == IndexFormat::U16 {
                            w::IndexFormat::Uint16
                        } else {
                            w::IndexFormat::Uint32
                        },
                    )),
                    range.bytes / i.index_format().width(),
                )
            } else {
                (None, count)
            };
            let mut bound = v.clone();
            bound.extend(f.clone());
            batch.draws.push(Draw {
                pipeline: p.clone(),
                bound,
                viewport,
                scissor: draw.scissor,
                buffers,
                index,
                count,
                instances: draw.instance_count,
            });
        }
        self.push_batch(batch);
        Ok(())
    }
}
