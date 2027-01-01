use super::*;
use pshd::portable::locations;

pub(crate) type Groups = Vec<Option<w::BindGroupLayout>>;
// Draws share entries in the frame's binding plan. Resolve the page numbers
// only after the entire transaction has passed physical staging preflight.
pub(crate) type Bound = Vec<usize>;
pub(crate) type Resolved = (u32, w::BindGroup, Vec<u32>);
pub(crate) struct Pending {
    index: u32,
    layout: w::BindGroupLayout,
    items: Vec<(u32, Planned)>,
    offsets: Vec<u32>,
}
enum Planned {
    Ready(Item),
    Uniform(usize, u64),
}
impl Pending {
    pub fn resolve(
        self,
        gpu: &Native,
        buffers: &[w::Buffer],
        cache: &mut GroupCache,
        metrics: &mut BackendMetrics,
    ) -> Result<Resolved, Error> {
        let items = self
            .items
            .into_iter()
            .map(|(binding, item)| {
                let item = match item {
                    Planned::Ready(item) => item,
                    Planned::Uniform(page, size) => Item::Buffer(buffers[page].clone(), 0, size),
                };
                (binding, item)
            })
            .collect();
        Ok((
            self.index,
            cache.bind(gpu, &self.layout, items, metrics)?,
            self.offsets,
        ))
    }
}

struct Page {
    logical_limit: u64,
    end: u64,
    data: Vec<u8>,
    // Compact source bytes, dynamically aligned destination bytes, copy size.
    spans: Vec<(u64, u64, u64)>,
}
#[derive(Default)]
pub(crate) struct Arena {
    pages: Vec<Page>,
}
impl Arena {
    fn uniform(
        &mut self,
        gpu: &Native,
        limits: UniformLimits,
        data: &[u8],
    ) -> Result<(usize, u32), Error> {
        let align = u64::from(gpu.limits.min_uniform_buffer_offset_alignment);
        let size = (data.len() as u64).next_multiple_of(4);
        if self
            .pages
            .last()
            .is_none_or(|p| p.end.next_multiple_of(align) + size > p.logical_limit)
        {
            if self.pages.len() >= limits.max_pages {
                return Err(Error::Graphics("uniform arena exhausted"));
            }
            self.pages.push(Page {
                logical_limit: u64::from(limits.page_bytes).max(size),
                end: 0,
                data: Vec::new(),
                spans: Vec::new(),
            });
        }
        let index = self.pages.len() - 1;
        let page = &mut self.pages[index];
        let offset = page.end.next_multiple_of(align);
        let start = page.data.len();
        page.data.extend_from_slice(data);
        page.data.resize(start + size as usize, 0);
        page.spans.push((start as u64, offset, size));
        page.end = offset + size;
        Ok((index, offset as u32))
    }
    pub fn preflight(&self, plan: &mut upload::Plan) -> Result<Vec<upload::Placement>, Error> {
        self.pages
            .iter()
            .map(|p| plan.reserve(p.data.len() as u64))
            .collect()
    }
    pub fn prepare(
        &self,
        gpu: &Native,
        buffers: &mut Vec<w::Buffer>,
        cache: &mut GroupCache,
        metrics: &mut BackendMetrics,
    ) -> Result<(), Error> {
        for (i, page) in self.pages.iter().enumerate() {
            if buffers
                .get(i)
                .is_some_and(|b| b.size() >= page.logical_limit)
            {
                continue;
            }
            let buffer = gpu.buffer(
                page.logical_limit,
                w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                false,
            )?;
            if let Some(old) = buffers.get_mut(i) {
                cache.remove_buffer(old);
                *old = buffer;
            } else {
                buffers.push(buffer);
            }
            metrics.uniform_pages += 1;
        }
        Ok(())
    }
    pub fn encode(
        &self,
        buffers: &[w::Buffer],
        locations: Vec<upload::Placement>,
        staging: &mut upload::Uploads<'_>,
        encoder: &mut w::CommandEncoder,
    ) -> Result<(), Error> {
        for ((page, buffer), location) in self.pages.iter().zip(buffers).zip(locations) {
            let (stage, local) = staging.put(location, &page.data, None)?;
            for &(src, dst, bytes) in &page.spans {
                encoder.copy_buffer_to_buffer(&stage, local + src, buffer, dst, bytes);
            }
        }
        Ok(())
    }
}
#[test]
fn retired_uniform_page_grows_in_either_order_and_evicts_its_bindings() -> Result<(), Error> {
    let gpu = Native::open(AdapterPolicy::HighPerformance)?;
    let layout = gpu
        .device
        .create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: None,
            entries: &[w::BindGroupLayoutEntry {
                binding: 0,
                visibility: w::ShaderStages::VERTEX,
                ty: w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
    let limits = UniformLimits {
        page_bytes: 16,
        max_pages: 1,
    };
    for (cold, hot) in [(16, 512), (512, 16)] {
        let mut arena = Arena::default();
        let mut cache = GroupCache::default();
        let mut metrics = BackendMetrics::default();
        let mut buffers = Vec::new();
        arena.uniform(&gpu, limits, &vec![1; cold])?;
        arena.prepare(&gpu, &mut buffers, &mut cache, &mut metrics)?;
        let first = buffers[0].clone();
        cache.bind(
            &gpu,
            &layout,
            vec![(0, Item::Buffer(first.clone(), 0, 16))],
            &mut metrics,
        )?;
        assert!(arena.uniform(&gpu, limits, &[0; 512]).is_err());
        assert_eq!(cache.0.len(), 1);
        arena = Arena::default();
        let (_, offset) = arena.uniform(&gpu, limits, &vec![2; hot])?;
        arena.prepare(&gpu, &mut buffers, &mut cache, &mut metrics)?;
        let next = buffers[0].clone();
        assert_eq!(offset, 0);
        assert_eq!(arena.pages.len(), 1);
        assert_eq!(first == next, cold >= hot);
        assert_eq!(cache.0.is_empty(), hot > cold);
    }
    Ok(())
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
    fn remove_buffer(&mut self, old: &w::Buffer) {
        self.0.retain(|(_, items), _| {
            !items
                .iter()
                .any(|(_, item)| matches!(item, Item::Buffer(buffer, ..) if buffer == old))
        });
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
                    let (page, offset) = self.arena.uniform(gpu, dev.config.uniform, data)?;
                    dev.metrics.uniform_bytes += data.len() as u64;
                    offsets[index].push(offset);
                    Planned::Uniform(page, abi.bytes.into())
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
                    Planned::Ready(Item::Buffer(buf.raw.clone(), 0, range.bytes.into()))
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
                        items[index].push((
                            loc.binding,
                            Planned::Ready(Item::Sampler(r.samplers.get(sampler)?.clone())),
                        ));
                    }
                    if matches!(b.resource, WriteTexture(_)) {
                        self.journal.record(&image.contents, 0);
                    }
                    Planned::Ready(Item::View(image.handle.view.clone()))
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
                bound.push(self.pending.len());
                self.pending.push(Pending {
                    index: i as u32,
                    layout: layout.clone(),
                    items: list,
                    offsets: std::mem::take(&mut offsets[i]),
                });
            }
        }
        Ok(bound)
    }
}
