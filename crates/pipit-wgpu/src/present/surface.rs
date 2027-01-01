use super::*;
use recovery::Action;

pub(crate) type Draw = (w::CommandBuffer, w::SurfaceTexture);

impl WgpuTarget<'_> {
    fn prepare(&mut self, gpu: &Native, source: &w::TextureView) -> Result<Option<Draw>, Error> {
        recovery::acquire(|| {
            let size = self.drawable_size()?;
            if size.contains(&0) {
                return Ok(Action::Skip);
            }
            self.configure(gpu, size)?;
            let blit = self
                .blit
                .as_ref()
                .ok_or(Error::Graphics("missing blit pipeline"))?;
            let group = blit.bind(gpu, source)?;
            let surface = self
                .surface
                .as_ref()
                .ok_or(Error::Graphics("missing surface"))?;
            let status = gpu.scoped("acquire drawable", || surface.get_current_texture())?;
            match recovery::classify(status)? {
                Action::Draw(drawable, suboptimal) => {
                    if suboptimal {
                        self.configured = None;
                    }
                    let command = blit.encode(gpu, &group, &drawable.texture)?;
                    Ok(Action::Draw((command, drawable), suboptimal))
                }
                Action::Reconfigure => {
                    self.configured = None;
                    Ok(Action::Reconfigure)
                }
                Action::Recreate => {
                    self.configured = None;
                    self.surface = None;
                    Ok(Action::Recreate)
                }
                Action::Skip => Ok(Action::Skip),
            }
        })
    }
}

impl GraphicsDevice {
    /// A clean host frame need not query or acquire the window at all.
    pub fn present_frame(
        &mut self,
        target: &mut WgpuTarget<'_>,
        source: Option<GpuTextureId>,
    ) -> Result<PresentOutcome, Error> {
        match source {
            None => Ok(PresentOutcome::Idle),
            Some(id) => self.present_texture(target, id),
        }
    }
}

impl PresentDevice for GraphicsDevice {
    type Target<'w> = WgpuTarget<'w>;

    fn present_texture<'w>(
        &mut self,
        target: &mut WgpuTarget<'w>,
        source: GpuTextureId,
    ) -> Result<PresentOutcome, Error> {
        Ok(if self.frame_and_present(target, source, |_| Ok(()))?? {
            PresentOutcome::Presented
        } else {
            PresentOutcome::SwapchainUnavailable
        })
    }

    fn frame_and_present<'f, 'w>(
        &'f mut self,
        target: &mut WgpuTarget<'w>,
        source: GpuTextureId,
        record: impl for<'tx> FnOnce(&mut Frame<'f, 'tx>) -> Result<(), Error>,
    ) -> Result<Result<bool, Error>, Error> {
        target.id.check(self)?;
        let mut frame = Frame::begin(self)?;
        record(&mut frame)?;
        let src = frame.dev.resources.images.get(source.key())?;
        src.contents.value()?;
        if src.desc.usage != TextureUsage::Color
            || src.desc.samples != SampleCount::One
            || src.desc.format != TextureFormat::Rgba8Unorm
        {
            return Err(Error::Graphics(
                "expected resolved RGBA8 presentation source",
            ));
        }
        let view = src.handle.view.clone();
        let (_, presented) = frame.submit_with(|gpu| target.prepare(gpu, &view))?;
        Ok(presented)
    }
}
