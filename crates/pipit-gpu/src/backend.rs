//! Shared implementation support. Typed insertion is the only way to mint
//! handles. Raw binding keys are never trusted without a device-local lookup.
pub mod queue;
pub mod state;
use crate::*;
pub use crate::{DeviceToken, handles::Table};
pub use queue::{Backend, Direction, Queue, Transaction, TransferPool};
pub use state::{Contents, Image, Journal, Stream};

pub struct Surface<T> {
    pub handle: T,
    pub desc: TextureDesc,
    pub contents: Contents,
}

impl<T> Surface<T> {
    /// Reject feedback and uninitialized reads before lowering a binding.
    pub fn binding(
        &self,
        resource: Resource<'_>,
        targets: &[u32],
        write_format: Option<TextureFormat>,
    ) -> Result<(), Error> {
        let key = match resource {
            Resource::Sampled { texture, .. }
            | Resource::ReadTexture(texture)
            | Resource::WriteTexture(texture) => texture,
            _ => return Err(Error::Graphics("expected texture binding")),
        };
        if targets.contains(&key) {
            return Err(Error::Graphics("attachment feedback loop"));
        }
        if matches!(resource, Resource::Sampled { .. }) {
            if self.desc.samples != SampleCount::One
                || !matches!(
                    self.desc.usage,
                    TextureUsage::Sampled | TextureUsage::Color | TextureUsage::Mipmapped
                )
            {
                return Err(Error::Graphics("expected sampleable texture"));
            }
        } else if self.desc.usage != TextureUsage::Storage {
            return Err(Error::Graphics("expected storage texture"));
        } else if matches!(resource, Resource::WriteTexture(_)) {
            return if write_format == Some(self.desc.format) {
                Ok(())
            } else {
                Err(Error::Graphics("write texture format mismatch"))
            };
        }
        self.contents.value().map(drop)
    }
}

pub struct Attachments<'a, T> {
    pub color: &'a Surface<T>,
    pub resolve: Option<&'a Surface<T>>,
    pub depth: Option<&'a Surface<T>>,
}

impl<T> Attachments<'_, T> {
    pub fn record(&self, journal: &mut Journal) {
        for image in [Some(self.color), self.resolve, self.depth]
            .into_iter()
            .flatten()
        {
            journal.record(&image.contents, 0);
        }
    }
}

impl<T> Table<Surface<T>> {
    pub fn attachments(
        &self,
        color: TextureDesc,
        depth_enabled: bool,
        targets: RenderTargets,
    ) -> Result<Attachments<'_, T>, Error> {
        let invalid = Error::Graphics("invalid color, resolve or depth attachment");
        if color.usage != TextureUsage::Color
            || depth_enabled != targets.depth.is_some()
            || (color.samples == SampleCount::Four) != targets.resolve.is_some()
        {
            return Err(invalid);
        }
        let attach = |id: GpuTextureId, expected, load| {
            let t = self.get(id.key())?;
            if t.desc != expected {
                return Err(Error::Graphics("attachment descriptor mismatch"));
            }
            if load {
                t.contents.value()?;
            }
            Ok(t)
        };
        if let LoadOp::Clear(c) = targets.load
            && !c.into_iter().all(f32::is_finite)
        {
            return Err(invalid);
        }
        let mut out = Attachments {
            color: attach(targets.color, color, targets.load == LoadOp::Load)?,
            resolve: None,
            depth: None,
        };
        if let Some(id) = targets.resolve {
            out.resolve = Some(attach(
                id,
                TextureDesc {
                    samples: SampleCount::One,
                    ..color
                },
                false,
            )?);
        }
        if let Some((id, op)) = targets.depth {
            if let DepthLoad::Clear(z) = op
                && !(0.0..=1.0).contains(&z)
            {
                return Err(invalid);
            }
            let depth = TextureDesc {
                format: TextureFormat::Depth32Float,
                usage: TextureUsage::Depth,
                ..color
            };
            out.depth = Some(attach(id, depth, op == DepthLoad::Load)?);
        }
        Ok(out)
    }
}

pub fn region_bytes(desc: TextureDesc, rect: Rect) -> Result<u32, Error> {
    rect.validate(desc.size)?;
    if rect != Rect::full(desc.size)
        && !matches!(
            desc.format,
            TextureFormat::R8Unorm | TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
        )
    {
        return Err(Error::Graphics(
            "compressed copies require the full texture",
        ));
    }
    TextureDesc {
        size: [rect.width, rect.height],
        // The transfer covers level zero, even for a one-pixel patch.
        usage: if desc.usage == TextureUsage::Mipmapped {
            TextureUsage::Sampled
        } else {
            desc.usage
        },
        ..desc
    }
    .transfer_bytes()
}
