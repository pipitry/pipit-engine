use super::*;

fn sdr(formats: &[w::TextureFormat]) -> Result<w::TextureFormat, Error> {
    use w::TextureFormat::*;
    formats
        .iter()
        .copied()
        .find(|f| matches!(f, Bgra8Unorm | Rgba8Unorm | Bgra8UnormSrgb | Rgba8UnormSrgb))
        .ok_or(Error::Graphics("no supported SDR surface format"))
}

impl WgpuTarget<'_> {
    pub(super) fn configure(&mut self, gpu: &Native, size: [u32; 2]) -> Result<(), Error> {
        if self.configured == Some(size) {
            return Ok(());
        }
        self.configured = None;
        if size.contains(&0)
            || size
                .iter()
                .any(|&v| v > gpu.limits.max_texture_dimension_2d)
        {
            return Err(Error::Graphics("invalid surface extent"));
        }
        recovery::configure(
            &mut self.surface,
            || {
                let surface = self.lease.create(&self.instance)?;
                if !gpu.adapter.is_surface_supported(&surface) {
                    return Err(Error::Graphics(
                        "replacement surface requires a new adapter",
                    ));
                }
                Ok(surface)
            },
            |surface| {
                let caps = surface.get_capabilities(&gpu.adapter);
                let format = sdr(&caps.formats)?;
                if self.blit.as_ref().is_none_or(|b| b.format != format) {
                    self.blit = Some(blit::Blit::new(gpu, format)?);
                }
                let config = w::SurfaceConfiguration {
                    usage: w::TextureUsages::RENDER_ATTACHMENT,
                    format,
                    color_space: w::SurfaceColorSpace::Auto,
                    width: size[0],
                    height: size[1],
                    present_mode: w::PresentMode::Fifo,
                    desired_maximum_frame_latency: 2,
                    alpha_mode: w::CompositeAlphaMode::Auto,
                    view_formats: vec![],
                };
                gpu.scoped("configure surface", || {
                    surface.configure(&gpu.device, &config)
                })
            },
        )?;
        self.configured = Some(size);
        Ok(())
    }
}

#[test]
fn only_auto_sdr_attachments() {
    use w::TextureFormat::*;
    for f in [Bgra8Unorm, Rgba8Unorm, Rgba8UnormSrgb, Bgra8UnormSrgb] {
        assert_eq!(sdr(&[Rgba16Float, f]), Ok(f));
    }
    assert!(sdr(&[Rgb10a2Unorm, Rgba16Float]).is_err());
    assert!(sdr(&[]).is_err());
}
