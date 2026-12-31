use super::*;
use pshd::portable::locations;

pub(crate) type Groups = Vec<Option<w::BindGroupLayout>>;
pub(crate) type Bound = Vec<(u32, w::BindGroup, Vec<u32>)>;

pub(crate) struct Page {
    pub buffer: w::Buffer,
    pub data: Vec<u8>,
}
#[derive(Default)]
pub(crate) struct Arena {
    pub pages: Vec<Page>,
    current: usize,
}
impl Arena {
    pub fn reset(&mut self) {
        for page in &mut self.pages {
            page.data.clear()
        }
        self.current = 0;
    }
    fn uniform(
        &mut self,
        gpu: &Native,
        limits: UniformLimits,
        data: &[u8],
        metrics: &mut BackendMetrics,
    ) -> Result<(w::Buffer, u32), Error> {
        let align = gpu.limits.min_uniform_buffer_offset_alignment as usize;
        let size = data.len().next_multiple_of(4);
        while let Some(p) = self.pages.get(self.current) {
            if p.data.len().next_multiple_of(align) + size <= p.buffer.size() as usize {
                break;
            }
            self.current += 1;
        }
        if self.current == self.pages.len() {
            if self.current >= limits.max_pages {
                return Err(Error::Graphics("uniform arena exhausted"));
            }
            let bytes = u64::from(limits.page_bytes).max(size as u64);
            let buffer = gpu.buffer(
                bytes,
                w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                false,
            )?;
            self.pages.push(Page {
                buffer,
                data: Vec::new(),
            });
            metrics.uniform_pages += 1;
        }
        let page = &mut self.pages[self.current];
        let offset = page.data.len().next_multiple_of(align);
        page.data.resize(offset + size, 0);
        page.data[offset..offset + data.len()].copy_from_slice(data);
        metrics.uniform_bytes += data.len() as u64;
        Ok((page.buffer.clone(), offset as u32))
    }
}
#[derive(Clone, PartialEq, Eq, Hash)]
enum Item {
    View(w::TextureView),
    Sampler(w::Sampler),
    Buffer(w::Buffer, u64, u64),
}
impl Item {
    fn resource(&self) -> w::BindingResource<'_> {
        match self {
            Self::View(v) => w::BindingResource::TextureView(v),
            Self::Sampler(s) => w::BindingResource::Sampler(s),
            Self::Buffer(buffer, offset, size) => w::BindingResource::Buffer(w::BufferBinding {
                buffer,
                offset: *offset,
                size: NonZeroU64::new(*size),
            }),
        }
    }
}
#[derive(Default)]
pub(crate) struct GroupCache(
    std::collections::HashMap<(w::BindGroupLayout, Vec<(u32, Item)>), w::BindGroup>,
);
impl GroupCache {
    fn bind(
        &mut self,
        gpu: &Native,
        layout: &w::BindGroupLayout,
        items: Vec<(u32, Item)>,
        metrics: &mut BackendMetrics,
    ) -> Result<w::BindGroup, Error> {
        let key = (layout.clone(), items.clone());
        if let Some(group) = self.0.get(&key) {
            metrics.bind_group_hits += 1;
            return Ok(group.clone());
        }
        let entries: Vec<_> = items
            .iter()
            .map(|(binding, item)| w::BindGroupEntry {
                binding: *binding,
                resource: item.resource(),
            })
            .collect();
        let group = gpu.scoped("bind resources", || {
            gpu.device.create_bind_group(&w::BindGroupDescriptor {
                label: None,
                layout,
                entries: &entries,
            })
        })?;
        if self.0.len() >= 256 {
            self.0.clear();
        }
        self.0.insert(key, group.clone());
        metrics.bind_groups += 1;
        Ok(group)
    }
    pub fn invalidate(&mut self) {
        self.0.clear();
    }
}
impl Frame<'_, '_> {
    pub(crate) fn bindings(
        &mut self,
        groups: &Groups,
        layout: &Layout,
        bindings: &[ComputeBinding<'_>],
        targets: &[u32],
        formats: &Formats,
    ) -> Result<Bound, Error> {
        let dev = &mut *self.dev;
        let gpu = &dev.gpu;
        let r = &dev.resources;
        let mut items: [Vec<_>; 4] = Default::default();
        let mut offsets: [Vec<_>; 4] = Default::default();
        for ((abi, slot, separate), b) in locations(layout).zip(bindings) {
            use Resource::*;
            let index = slot.group as usize;
            let item = match b.resource {
                Uniform(data) => {
                    let (buf, offset) = dev.flights[self.slot].arena.uniform(
                        gpu,
                        dev.config.uniform,
                        data,
                        &mut dev.metrics,
                    )?;
                    offsets[index].push(offset);
                    Item::Buffer(buf, 0, abi.bytes.into())
                }
                ReadBuffer(range) | WriteBuffer(range) => {
                    let buf = r.buffer(range)?;
                    if buf.stream.kind != BufferKind::Storage
                        || range.offset != 0
                        || range.bytes != range.capacity
                        || u64::from(range.bytes) > gpu.limits.max_storage_buffer_binding_size
                    {
                        return Err(Error::Graphics("storage requires a whole storage buffer"));
                    }
                    if matches!(b.resource, ReadBuffer(_)) {
                        buf.stream.contents.value()?;
                    } else {
                        self.journal.record(&buf.stream.contents, 0);
                    }
                    Item::Buffer(buf.raw.clone(), 0, range.bytes.into())
                }
                Sampled { texture, .. } | ReadTexture(texture) | WriteTexture(texture) => {
                    let image = r.images.get(texture)?;
                    image.binding(
                        b.resource,
                        targets,
                        formats.get(abi.slot as usize).copied().flatten(),
                    )?;
                    if let Sampled { sampler, .. } = b.resource {
                        let loc = separate.ok_or(Error::Shader("missing sampler"))?;
                        items[index]
                            .push((loc.binding, Item::Sampler(r.samplers.get(sampler)?.clone())));
                    }
                    if matches!(b.resource, WriteTexture(_)) {
                        self.journal.record(&image.contents, 0);
                    }
                    Item::View(image.handle.view.clone())
                }
            };
            items[index].push((slot.binding, item));
        }
        let mut bound = Vec::new();
        for (i, list) in items.into_iter().enumerate() {
            if !list.is_empty() {
                let layout = groups
                    .get(i)
                    .and_then(Option::as_ref)
                    .ok_or(Error::Shader("missing group"))?;
                let group = dev.groups.bind(gpu, layout, list, &mut dev.metrics)?;
                bound.push((i as u32, group, std::mem::take(&mut offsets[i])));
            }
        }
        Ok(bound)
    }
}
