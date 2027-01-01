use super::*;

pub(super) fn format(f: TextureFormat) -> g::TextureFormat {
    use TextureFormat::*;
    match f {
        R8Unorm => g::TextureFormat::R8Unorm,
        Rgba8Unorm => g::TextureFormat::Rgba8Unorm,
        Rgba8UnormSrgb => g::TextureFormat::Rgba8UnormSrgb,
        Bc7Unorm => g::TextureFormat::Bc7Unorm,
        Bc7UnormSrgb => g::TextureFormat::Bc7UnormSrgb,
        Astc4x4Unorm => g::TextureFormat::Astc4x4Unorm,
        Astc4x4UnormSrgb => g::TextureFormat::Astc4x4UnormSrgb,
    }
}
pub(super) fn sampled(desc: TextureDescriptor, decode: bool) -> g::TextureDesc {
    g::TextureDesc {
        size: desc.size,
        format: format(desc.format.sampling_format(decode)),
        usage: g::TextureUsage::Sampled,
        samples: g::SampleCount::One,
    }
}
struct Resident {
    texture: g::GpuTextureId,
    sampler: g::GpuSamplerId,
    ready: bool,
}
impl Resident {
    fn create(
        gpu: &mut impl GpuDevice,
        desc: TextureDescriptor,
        decode: bool,
    ) -> Result<Self, Error> {
        let mut spec = sampled(desc, decode);
        if desc.filter == SamplerFilter::Trilinear {
            let mip = g::TextureDesc {
                usage: g::TextureUsage::Mipmapped,
                ..spec
            };
            if gpu.supports_texture(mip) {
                spec = mip;
            }
        }
        let texture = gpu.gpu_texture(spec)?;
        let filter = filter(desc.filter);
        let address = match desc.address_mode {
            AddressMode::ClampToEdge => g::AddressMode::ClampToEdge,
            AddressMode::Repeat => g::AddressMode::Repeat,
        };
        let sampler = gpu.gpu_sampler(filter, address).inspect_err(|_| {
            let _ = gpu.release_texture(texture);
        })?;
        Ok(Self {
            texture,
            sampler,
            ready: false,
        })
    }
    fn release(&self, gpu: &mut impl GpuDevice) {
        let _ = gpu.release_texture(self.texture);
        let _ = gpu.release_sampler(self.sampler);
    }
}

#[derive(Default)]
pub(super) struct Assets {
    images: HashMap<TextureId, Resident>,
    pub buffers: HashMap<BufferId, g::GpuBufferId>,
    tickets: Vec<(TextureId, UploadTicket)>,
    scratch: Vec<u8>,
    streams: HashMap<u64, InstanceStream>,
    // All segments share a single camera-local stream. Never overwrite it
    // between draws: drivers may execute every transfer before any draw.
    pub quads: Vec<QuadInstance>,
    staged: Option<InstanceStream>,
}

struct InstanceStream {
    buffer: g::GpuBufferId,
    // Compare to the last committed upload, not the last CPU preparation.
    mirror: Vec<QuadInstance>,
}
impl Assets {
    pub fn stats(&self, r: &mut RenderReceipt) {
        r.live_textures = self.images.len();
        r.live_buffers = self.buffers.len() + self.streams.len();
    }
    pub fn buffer(&self, id: BufferId) -> Result<g::GpuBufferId, Error> {
        self.buffers.get(&id).copied().ok_or(UNKNOWN)
    }
    pub fn sample(&self, pool: &Pool, source: ImageSource) -> Result<Resource<'static>, Error> {
        let (image, sampler) = match source {
            ImageSource::Texture(id) => {
                let t = self.images.get(&id).ok_or(UNKNOWN)?;
                (t.texture, t.sampler)
            }
            ImageSource::Target { camera, generation } => {
                let t = pool.target(camera, generation)?;
                (t.output(), t.sampler)
            }
        };
        Ok(Resource::Sampled {
            texture: image.key(),
            sampler: sampler.key(),
        })
    }
    pub fn prepare(
        &mut self,
        gpu: &mut impl GpuDevice,
        textures: &mut TextureRegistry,
        id: TextureId,
    ) -> Result<(), Error> {
        let t = textures.get(id).ok_or(UNKNOWN)?;
        let resident = match self.images.entry(id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(Resident::create(gpu, t.descriptor(), t.hardware_decode())?)
            }
        };
        if (resident.ready && t.dirty_rect().is_none())
            || self.tickets.iter().any(|(k, _)| *k == id)
        {
            return Ok(());
        }
        let ticket = textures
            .begin_upload(id, u64::from(resident.texture.key()))
            .map_err(|_| Error::Graphics("texture needs valid CPU pixels"))?;
        self.tickets.push((id, ticket));
        Ok(())
    }
    pub fn upload(
        &mut self,
        frame: &mut dyn GpuFrame,
        textures: &TextureRegistry,
        r: &mut RenderReceipt,
    ) -> Result<(), Error> {
        for &(id, _) in &self.tickets {
            let image = self.images.get(&id).ok_or(UNKNOWN)?;
            let t = textures.get(id).ok_or(UNKNOWN)?;
            let d = t.descriptor();
            let pixels = t.pixels().ok_or(UNKNOWN)?;
            let full = Rect::full(d.size);
            let dirty = t.dirty_rect().unwrap_or(full);
            let (side, stride) = d.format.block();
            if image.ready && dirty != full && side == 1 {
                self.scratch.clear();
                for y in dirty.y..dirty.y + dirty.height {
                    let start = (y * d.size[0] + dirty.x) as usize * stride;
                    self.scratch
                        .extend_from_slice(&pixels[start..start + dirty.width as usize * stride]);
                }
                frame.patch_texture(image.texture, rect(dirty), &self.scratch)?;
                r.uploaded_texture_bytes += self.scratch.len();
            } else {
                frame.write_texture(image.texture, pixels)?;
                r.uploaded_texture_bytes += pixels.len();
            }
            r.uploaded_textures += 1;
        }
        Ok(())
    }
    pub fn prepare_instances(
        &mut self,
        gpu: &mut impl GpuDevice,
        camera: u64,
    ) -> Result<(), Error> {
        let bytes =
            u32::try_from(size_of_val(self.quads.as_slice())).map_err(|_| Error::InvalidLimits)?;
        if bytes != 0
            && self
                .streams
                .get(&camera)
                .is_none_or(|s| s.buffer.range().bytes < bytes)
        {
            // New storage must be fully initialized. Grow geometrically within
            // the transfer slice; padding must never evict a second upload.
            let stride = size_of::<QuadInstance>() as u32;
            let limit = gpu.padded_upload(bytes)? / stride;
            let count = (bytes / stride).next_power_of_two().min(limit);
            let buffer = gpu.gpu_buffer(g::BufferKind::Storage, count * stride)?;
            let mut mirror = Vec::with_capacity(count as usize);
            mirror.extend_from_slice(&self.quads);
            mirror.resize(count as usize, QuadInstance::default());
            self.staged = Some(InstanceStream { buffer, mirror });
        }
        Ok(())
    }
    pub fn release_stream(&mut self, gpu: &mut impl GpuDevice, camera: u64) {
        if let Some(stream) = self.streams.remove(&camera) {
            let _ = gpu.release_buffer(stream.buffer);
        }
    }
    pub fn instances(
        &self,
        frame: &mut dyn GpuFrame,
        camera: u64,
        r: &mut RenderReceipt,
    ) -> Result<g::GpuBufferId, Error> {
        if let Some(stream) = &self.staged {
            frame.write_buffer(stream.buffer, 0, bytemuck::cast_slice(&stream.mirror))?;
            r.uploaded_instances += 1;
            return Ok(stream.buffer);
        }
        let stream = self.streams.get(&camera).ok_or(UNKNOWN)?;
        if !stream.mirror.starts_with(&self.quads) {
            frame.write_buffer(stream.buffer, 0, bytemuck::cast_slice(&self.quads))?;
            r.uploaded_instances += 1;
        }
        Ok(stream.buffer)
    }
    pub fn rollback(&mut self, gpu: &mut impl GpuDevice, plan: &Plan, r: &RenderReceipt) {
        let uncertain = gpu.stats().recovery_required;
        if let Some(stream) = self.staged.take() {
            let _ = gpu.release_buffer(stream.buffer);
        } else if uncertain
            && r.uploaded_instances != 0
            && let Some(v) = plan.view
        {
            // An uncertain partial upload invalidates the entire allocation.
            self.release_stream(gpu, v.camera_id);
        }
        if uncertain {
            // Uploads are encoded in ticket order. A later preparation or
            // transfer failure cannot invalidate an untouched resident.
            for (id, _) in &self.tickets[..r.uploaded_textures] {
                if let Some(t) = self.images.get_mut(id) {
                    t.ready = false;
                }
            }
        }
    }
    pub fn finish(
        &mut self,
        gpu: &mut impl GpuDevice,
        textures: &mut TextureRegistry,
        plan: &Plan,
        r: &RenderReceipt,
    ) {
        for (id, ticket) in self.tickets.drain(..) {
            // Never acknowledge a stale ticket; retry its CPU data next draw.
            if let Some(t) = self.images.get_mut(&id) {
                t.ready = textures.finish_upload(ticket).is_ok();
            }
        }
        if r.uploaded_instances != 0
            && let Some(v) = plan.view
        {
            if let Some(mut stream) = self.staged.take() {
                stream.mirror.truncate(self.quads.len());
                if let Some(old) = self.streams.insert(v.camera_id, stream) {
                    let _ = gpu.release_buffer(old.buffer);
                }
                return;
            }
            if let Some(stream) = self.streams.get_mut(&v.camera_id) {
                stream.mirror.clear();
                stream.mirror.extend_from_slice(&self.quads);
            }
        }
    }
    pub fn reset(&mut self, gpu: &mut impl GpuDevice, textures: &TextureRegistry) {
        self.tickets.clear();
        self.images.retain(|id, t| {
            if textures.get(*id).is_some() {
                true
            } else {
                t.release(gpu);
                false
            }
        });
    }
    pub fn release(&mut self, gpu: &mut impl GpuDevice) {
        for (_, t) in self.images.drain() {
            t.release(gpu);
        }
        for b in self
            .buffers
            .drain()
            .map(|(_, b)| b)
            .chain(self.streams.drain().map(|(_, s)| s.buffer))
        {
            let _ = gpu.release_buffer(b);
        }
    }
}
