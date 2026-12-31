use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Raster {
    pub color: g::TextureFormat,
    pub samples: g::SampleCount,
    pub depth: bool,
}

impl Raster {
    pub fn new(key: CameraKey) -> Self {
        Self {
            color: if key.encodes_srgb() {
                g::TextureFormat::Rgba8Unorm
            } else {
                g::TextureFormat::Rgba8UnormSrgb
            },
            samples: match key.samples {
                SampleCount::X1 => g::SampleCount::One,
                SampleCount::X4 => g::SampleCount::Four,
            },
            depth: key.depth.is_some(),
        }
    }
}

// Capability checks and allocation must include exactly the same attachments.
struct Attachments {
    color: g::TextureDesc,
    depth: Option<g::TextureDesc>,
    resolve: Option<g::TextureDesc>,
    stored: Option<g::TextureDesc>,
}
impl Attachments {
    fn new(key: CameraKey, size: [u32; 2]) -> Self {
        let raster = Raster::new(key);
        let color = g::TextureDesc {
            size,
            format: raster.color,
            usage: g::TextureUsage::Color,
            samples: raster.samples,
        };
        let single = g::TextureDesc {
            samples: g::SampleCount::One,
            ..color
        };
        Self {
            color,
            depth: raster.depth.then_some(g::TextureDesc {
                format: g::TextureFormat::Depth32Float,
                usage: g::TextureUsage::Depth,
                ..color
            }),
            resolve: (key.samples == SampleCount::X4).then_some(single),
            stored: (key.format.srgb() && key.composite == CompositeSpace::Srgb).then_some(
                g::TextureDesc {
                    format: g::TextureFormat::Rgba8UnormSrgb,
                    ..single
                },
            ),
        }
    }
    fn supported(self, supports: impl Fn(g::TextureDesc) -> bool) -> bool {
        [Some(self.color), self.depth, self.resolve, self.stored]
            .into_iter()
            .flatten()
            .all(supports)
    }
}

fn valid_format(key: CameraKey) -> bool {
    matches!(
        key.format,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    ) && (key.composite != CompositeSpace::Linear || key.format.srgb())
}

impl<G: GpuDevice> Submitter<'_, '_, G> {
    /// Stronger than has_target: only the still-live, identically configured
    /// attachment can provide the preserved pixels for an incremental redraw.
    pub fn retains_view(&self, view: View) -> bool {
        self.pool
            .get(view.camera_id)
            .is_some_and(|t| t.view == view)
    }
    /// Select the shader interpretation for a sampled binding. Target metadata
    /// comes from the same live generation as the texture, never its UI alias.
    pub fn image_sample(&self, source: ImageSource) -> Result<ImageSample, Error> {
        self.pool.image_sample(source)
    }
    /// Format and sample support for all attachments, not a memory reservation.
    pub fn supports_target(&self, key: CameraKey) -> bool {
        valid_format(key)
            && Attachments::new(key, [1; 2]).supported(|desc| self.gpu.supports_texture(desc))
    }
}

/// Never reuse another view's color/depth history. The sRGB storage copy
/// is separate only when blending must operate on encoded values.
pub(super) struct Target {
    pub view: View,
    color: g::GpuTextureId,
    depth: Option<g::GpuTextureId>,
    resolve: Option<g::GpuTextureId>,
    stored: Option<g::GpuTextureId>,
    pub sampler: g::GpuSamplerId,
    filter: SamplerFilter,
}
impl Target {
    fn create(gpu: &mut impl GpuDevice, view: View) -> Result<Self, Error> {
        let desc = Attachments::new(view.key, view.camera.target());
        let sampler = gpu.gpu_sampler(g::Filter::Linear, g::AddressMode::ClampToEdge)?;
        let color = gpu.gpu_texture(desc.color).inspect_err(|_| {
            let _ = gpu.release_sampler(sampler);
        })?;
        let mut t = Self {
            view,
            color,
            sampler,
            filter: SamplerFilter::Linear,
            depth: None,
            resolve: None,
            stored: None,
        };
        let extra = (|| {
            t.depth = desc.depth.map(|d| gpu.gpu_texture(d)).transpose()?;
            t.resolve = desc.resolve.map(|d| gpu.gpu_texture(d)).transpose()?;
            t.stored = desc.stored.map(|d| gpu.gpu_texture(d)).transpose()?;
            Ok(())
        })();
        if let Err(error) = extra {
            t.release(gpu);
            return Err(error);
        }
        Ok(t)
    }
    fn release(self, gpu: &mut impl GpuDevice) {
        for id in [Some(self.color), self.depth, self.resolve, self.stored]
            .into_iter()
            .flatten()
        {
            let _ = gpu.release_texture(id);
        }
        let _ = gpu.release_sampler(self.sampler);
    }
    pub fn output(&self) -> g::GpuTextureId {
        self.stored.or(self.resolve).unwrap_or(self.color)
    }
    pub fn store(&self, frame: &mut dyn GpuFrame, store: &Store<'_>) -> Result<(), Error> {
        let Some(dst) = self.stored else {
            return Ok(());
        };
        let size = self.view.camera.target();
        let targets = g::RenderTargets::new(dst, g::LoadOp::Clear([0.; 4]));
        frame.custom_pass(
            store.id.ok_or(INVALID)?,
            targets,
            &g::CustomDrawPass {
                program: store.program,
                vertex: &[],
                fragment: &[g::DrawBinding {
                    slot: 0,
                    resource: Resource::Sampled {
                        texture: self.resolve.unwrap_or(self.color).key(),
                        sampler: self.sampler.key(),
                    },
                }],
                blend: g::Blend::Opaque,
                size,
                draws: &[g::DrawStream::procedural(3, 1, g::Rect::full(size))],
            },
        )
    }
    pub fn pass(&self, load: LoadOp, viewport: Rect) -> g::RenderTargets {
        let (load, z) = match load {
            LoadOp::Load => (g::LoadOp::Load, g::DepthLoad::Load),
            LoadOp::Clear(c) => (g::LoadOp::Clear(c), g::DepthLoad::Clear(0.)),
        };
        g::RenderTargets {
            color: self.color,
            load,
            resolve: self.resolve,
            depth: self.depth.map(|d| (d, z)),
            viewport: Some(rect(viewport)),
        }
    }
}

#[derive(Default)]
pub(super) struct Pool {
    active: HashMap<u64, Target>,
    generations: HashMap<u64, u64>,
    staged: Option<Target>,
    retired: Vec<(u64, Target)>,
    retired_samplers: Vec<(u64, g::GpuSamplerId)>,
    live: usize,
    peak: usize,
}
impl Pool {
    pub fn set_sampler(
        &mut self,
        gpu: &mut impl GpuDevice,
        id: u64,
        mode: SamplerFilter,
    ) -> Result<(), Error> {
        // A failed fence acquisition has no serial to retire against.
        if gpu.stats().recovery_required {
            return Err(Error::RecoveryRequired);
        }
        let target = self.active.get_mut(&id).ok_or(UNKNOWN)?;
        if target.filter != mode {
            let sampler = gpu.gpu_sampler(filter(mode), g::AddressMode::ClampToEdge)?;
            // Later views may have sampled this target after its last draw.
            self.retired_samplers
                .push((gpu.stats().submitted, target.sampler));
            target.sampler = sampler;
            target.filter = mode;
        }
        Ok(())
    }
    pub fn get(&self, id: u64) -> Option<&Target> {
        self.staged
            .as_ref()
            .filter(|t| t.view.camera_id == id)
            .or_else(|| self.active.get(&id))
    }
    pub fn target(&self, camera: u64, generation: u64) -> Result<&Target, Error> {
        self.get(camera)
            .filter(|t| t.view.generation == generation)
            .ok_or(UNKNOWN)
    }
    pub fn image_sample(&self, source: ImageSource) -> Result<ImageSample, Error> {
        match source {
            ImageSource::Texture(_) => Ok(ImageSample::Texture),
            ImageSource::Target { camera, generation } => {
                Ok(self.target(camera, generation)?.view.key.target_sample())
            }
        }
    }
    pub fn stage(&mut self, gpu: &mut impl GpuDevice, view: View) -> Result<(), Error> {
        let key = view.key;
        if !valid_format(key) || key.projection.matrix(&view.camera).is_none() {
            return Err(Error::Graphics("invalid view key"));
        }
        let id = view.camera_id;
        if let Some(t) = self.active.get(&id)
            && t.view.generation == view.generation
            && t.view.camera.target() == view.camera.target()
            && t.view.key.format == key.format
            && Raster::new(t.view.key) == Raster::new(key)
        {
            return Ok(());
        }
        if self
            .generations
            .get(&id)
            .is_some_and(|&g| g >= view.generation)
            || view.camera.load() == LoadOp::Load
        {
            return Err(Error::Graphics(
                "new attachment requires a fresh generation and clear",
            ));
        }
        self.staged = Some(Target::create(gpu, view)?);
        self.live += usize::from(key.samples == SampleCount::X4);
        self.peak = self.peak.max(self.live);
        Ok(())
    }
    pub fn rollback(&mut self, gpu: &mut impl GpuDevice) {
        if let Some(t) = self.staged.take() {
            self.free(gpu, t);
        }
    }
    pub fn commit(&mut self, serial: u64) {
        if let Some(t) = self.staged.take() {
            let id = t.view.camera_id;
            self.retire(id, serial);
            self.generations.insert(id, t.view.generation);
            self.active.insert(id, t);
        }
    }
    pub fn retire(&mut self, id: u64, serial: u64) {
        if let Some(t) = self.active.remove(&id) {
            self.retired.push((serial, t));
        }
    }
    pub fn forget(&mut self, id: u64) {
        self.generations.remove(&id);
    }
    fn free(&mut self, gpu: &mut impl GpuDevice, t: Target) {
        self.live -= usize::from(t.resolve.is_some());
        t.release(gpu);
    }
    pub fn collect(&mut self, gpu: &mut impl GpuDevice, done: u64) {
        self.retired_samplers.retain(|&(serial, sampler)| {
            if serial <= done {
                let _ = gpu.release_sampler(sampler);
            }
            serial > done
        });
        let mut i = 0;
        while i < self.retired.len() {
            if self.retired[i].0 <= done {
                let (_, t) = self.retired.swap_remove(i);
                self.free(gpu, t);
            } else {
                i += 1;
            }
        }
    }
    pub fn stats(&self, r: &mut RenderReceipt) {
        r.live_targets = self.active.len();
        r.tracked_cameras = self.generations.len();
        r.msaa_attachments = self.live;
        r.msaa_peak_attachments = self.peak;
    }
    pub fn release(&mut self, gpu: &mut impl GpuDevice) {
        self.rollback(gpu);
        self.collect(gpu, u64::MAX);
        for (_, t) in self.active.drain() {
            t.release(gpu);
        }
    }
}

#[test]
fn target_support_checks_msaa_depth_resolve_and_storage() {
    use g::{
        SampleCount::Four,
        TextureFormat::{Depth32Float, Rgba8Unorm, Rgba8UnormSrgb},
    };
    let key = CameraKey::perspective(1., 0.1, 100.);
    let target = || Attachments::new(key, [4; 2]);
    assert!(target().supported(|_| true));
    assert!(!target().supported(|d| d.samples != Four));
    assert!(!target().supported(|d| d.format != Depth32Float));
    assert!(!target().supported(|d| d.format != Depth32Float || d.samples != Four));
    assert!(!target().supported(|d| d.format != Rgba8Unorm || d.samples == Four));
    assert!(!target().supported(|d| d.format != Rgba8UnormSrgb));
    assert!(
        Attachments::new(CameraKey::WINDOW, [4; 2])
            .supported(|d| d.format == Rgba8Unorm && d.samples != Four)
    );
}
