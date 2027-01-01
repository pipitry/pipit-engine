use super::*;
use w::{TextureFormat as F, TextureFormatFeatureFlags as Flags, TextureUsages as U};

pub(crate) fn pixel(format: TextureFormat) -> F {
    use TextureFormat::*;
    match format {
        R8Unorm => F::R8Unorm,
        Rgba8Unorm => F::Rgba8Unorm,
        Rgba8UnormSrgb => F::Rgba8UnormSrgb,
        Depth32Float => F::Depth32Float,
        Bc7Unorm => F::Bc7RgbaUnorm,
        Bc7UnormSrgb => F::Bc7RgbaUnormSrgb,
        Astc4x4Unorm | Astc4x4UnormSrgb => F::Astc {
            block: w::AstcBlock::B4x4,
            channel: if format == Astc4x4Unorm {
                w::AstcChannel::Unorm
            } else {
                w::AstcChannel::UnormSrgb
            },
        },
    }
}
fn usage(d: TextureDesc) -> U {
    let ordinary = U::COPY_SRC | U::COPY_DST | U::TEXTURE_BINDING;
    match d.usage {
        TextureUsage::Depth => U::RENDER_ATTACHMENT,
        TextureUsage::Color if d.samples == SampleCount::Four => U::RENDER_ATTACHMENT,
        TextureUsage::Color | TextureUsage::Mipmapped => ordinary | U::RENDER_ATTACHMENT,
        TextureUsage::Sampled => ordinary,
        TextureUsage::Storage => ordinary | U::STORAGE_BINDING,
    }
}
pub(crate) fn extent(width: u32, height: u32) -> w::Extent3d {
    w::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}
impl Native {
    fn properties(&self, f: F) -> w::TextureFormatFeatures {
        if self
            .device
            .features()
            .contains(w::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
        {
            self.adapter.get_texture_format_features(f)
        } else {
            f.guaranteed_format_features(self.device.features())
        }
    }
    pub fn storage(&self, format: TextureFormat, read: bool) -> bool {
        if (read || format == TextureFormat::R8Unorm)
            && !self
                .device
                .features()
                .contains(w::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
        {
            return false;
        }
        let props = self.properties(pixel(format));
        props.allowed_usages.contains(U::STORAGE_BINDING)
            && props.flags.contains(if read {
                Flags::STORAGE_READ_WRITE
            } else {
                Flags::STORAGE_WRITE_ONLY
            })
    }
    pub fn supports(&self, d: TextureDesc) -> bool {
        let f = pixel(d.format);
        let [width, height] = d.size;
        let (x, y) = f.block_dimensions();
        if d.validate().is_err()
            || width.max(height) > self.limits.max_texture_dimension_2d
            || !width.is_multiple_of(x)
            || !height.is_multiple_of(y)
            || !self.device.features().contains(f.required_features())
        {
            return false;
        }
        let p = self.properties(f);
        let flags = p.flags;
        p.allowed_usages.contains(usage(d))
            && (d.samples == SampleCount::One
                || flags.contains(Flags::MULTISAMPLE_X4)
                    && (d.usage == TextureUsage::Depth
                        || flags.contains(Flags::MULTISAMPLE_RESOLVE)))
            && match d.usage {
                TextureUsage::Storage => {
                    self.storage(d.format, false) || self.storage(d.format, true)
                }
                TextureUsage::Depth => true,
                _ => flags.contains(Flags::FILTERABLE),
            }
    }
    pub fn texture(&self, d: TextureDesc) -> Result<Image, Error> {
        if !self.supports(d) {
            return Err(Error::Graphics("unsupported texture descriptor"));
        }
        let [width, height] = d.size;
        self.scoped("create texture", || {
            let texture = self.device.create_texture(&w::TextureDescriptor {
                label: None,
                size: extent(width, height),
                mip_level_count: if d.usage == TextureUsage::Mipmapped {
                    1 + width.max(height).ilog2()
                } else {
                    1
                },
                sample_count: d.samples as u32,
                dimension: w::TextureDimension::D2,
                format: pixel(d.format),
                usage: usage(d),
                view_formats: &[],
                texture_binding_view_dimension: Some(w::TextureViewDimension::D2),
            });
            let view = texture.create_view(&Default::default());
            Image { texture, view }
        })
    }
    pub fn stage_limits(&self, layout: &Layout) -> Result<(), Error> {
        check_uniforms(layout)?;
        let l = &self.limits;
        let count = |k| layout.count(k);
        let s = count(Kind::Sampler);
        let buffers = count(Kind::ReadBuffer) + count(Kind::WriteBuffer);
        let [x, y, z] = layout.workgroup();
        if s > l.max_samplers_per_shader_stage
            || s + count(Kind::ReadTexture) > l.max_sampled_textures_per_shader_stage
            || buffers > l.max_storage_buffers_per_shader_stage
            || count(Kind::WriteTexture) > l.max_storage_textures_per_shader_stage
            || count(Kind::Uniform) > l.max_uniform_buffers_per_shader_stage
            || layout.bindings().iter().any(|b| {
                b.kind == Kind::Uniform && u64::from(b.bytes) > l.max_uniform_buffer_binding_size
            })
            || match layout.stage() {
                Stage::Vertex => buffers > l.max_storage_buffers_in_vertex_stage,
                Stage::Fragment => buffers > l.max_storage_buffers_in_fragment_stage,
                Stage::Compute => {
                    x > l.max_compute_workgroup_size_x
                        || y > l.max_compute_workgroup_size_y
                        || z > l.max_compute_workgroup_size_z
                        || x * y * z > l.max_compute_invocations_per_workgroup
                }
            }
        {
            return Err(Error::InvalidLimits);
        }
        Ok(())
    }
}
