use super::*;

pub(super) struct Resources<'p> {
    pub program: &'p Program<'p>,
    pub patch_program: &'p Program<'p>,
    pub ui: CustomPipelineId<'p>,
    pub patch: CustomPipelineId<'p>,
    pub atlas: GpuTextureId,
    pub sampler: GpuSamplerId,
    pub instances: GpuBufferId,
    pub rows: GpuBufferId,
    pub size: [u32; 2],
}

impl<'p> Resources<'p> {
    pub fn capacity(&self) -> usize {
        self.instances.range().capacity as usize
    }

    pub fn new(
        device: &mut GraphicsDevice<'_>,
        program: &'p Program<'p>,
        patch_program: &'p Program<'p>,
        size: [u32; 2],
        capacity: u32,
        scratch: &mut Vec<u8>,
    ) -> Result<Self, Error> {
        let bytes = capacity
            .checked_mul(size_of::<UiInstance>() as u32)
            .filter(|n| (1..=1 << 30).contains(n))
            .ok_or(Error::InvalidLimits)?;
        let desc = TextureDesc {
            size,
            format: TextureFormat::R8Unorm,
            usage: TextureUsage::Color,
            samples: SampleCount::One,
        };
        let packed = desc.transfer_bytes()?.next_multiple_of(4);
        scratch
            .try_reserve_exact(bytes.max(packed) as usize)
            .map_err(|_| Error::InvalidLimits)?;
        scratch.resize(bytes.max(packed) as usize, 0);
        let mut pending = Pending::default();
        let result = (|| {
            let ui = device.custom_pipeline(
                program,
                PipelineDesc {
                    blend: Blend::Straight,
                    ..Default::default()
                },
            )?;
            pending.ui = Some(ui);
            let patch = device.custom_pipeline(
                patch_program,
                PipelineDesc {
                    color: desc.format,
                    ..Default::default()
                },
            )?;
            pending.patch = Some(patch);
            let atlas = device.gpu_texture(desc)?;
            pending.atlas = Some(atlas);
            let sampler = device.gpu_sampler(Filter::Linear, AddressMode::ClampToEdge)?;
            pending.sampler = Some(sampler);
            let instances = device.gpu_buffer(BufferKind::Storage, bytes)?;
            pending.instances = Some(instances);
            let rows = device.gpu_buffer(BufferKind::Storage, packed)?;
            pending.rows = Some(rows);
            // Core requires a complete first write before partial buffer copies.
            let _ = device.frame(|cmd| {
                cmd.write_buffer(instances, 0, &scratch[..bytes as usize])?;
                cmd.write_buffer(rows, 0, &scratch[..packed as usize])
            })?;
            Ok(Self {
                program,
                patch_program,
                ui,
                patch,
                atlas,
                sampler,
                instances,
                rows,
                size,
            })
        })();
        if result.is_err() {
            pending.rollback(device);
        }
        result
    }

    pub fn release(self, device: &mut GraphicsDevice<'_>) -> Result<(), Error> {
        device.release_buffer(self.rows)?;
        device.release_buffer(self.instances)?;
        device.release_sampler(self.sampler)?;
        device.release_texture(self.atlas)?;
        device.release_custom_pipeline(self.patch)?;
        device.release_custom_pipeline(self.ui)
    }
}

#[derive(Default)]
struct Pending<'p> {
    ui: Option<CustomPipelineId<'p>>,
    patch: Option<CustomPipelineId<'p>>,
    atlas: Option<GpuTextureId>,
    sampler: Option<GpuSamplerId>,
    instances: Option<GpuBufferId>,
    rows: Option<GpuBufferId>,
}

impl Pending<'_> {
    fn rollback(self, device: &mut GraphicsDevice<'_>) {
        for buffer in self.rows.into_iter().chain(self.instances) {
            let _ = device.release_buffer(buffer);
        }
        if let Some(id) = self.sampler {
            let _ = device.release_sampler(id);
        }
        if let Some(id) = self.atlas {
            let _ = device.release_texture(id);
        }
        for pipe in self.patch.into_iter().chain(self.ui) {
            let _ = device.release_custom_pipeline(pipe);
        }
    }
}
