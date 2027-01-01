use super::*;
use capabilities::extent;

pub(crate) enum Copy {
    Buffer {
        location: upload::Placement,
        dst: w::Buffer,
        offset: u64,
        data: Vec<u8>,
    },
    Texture {
        location: upload::Placement,
        dst: w::Texture,
        rect: Rect,
        data: Vec<u8>,
        pitch: u32,
        rows: u32,
    },
    ReadBuffer {
        src: w::Buffer,
        offset: u64,
        dst: readback::Shared,
        bytes: u64,
    },
    ReadTexture {
        src: w::Texture,
        rect: Rect,
        dst: readback::Shared,
        pitch: u32,
        rows: u32,
    },
}
pub(crate) fn padded(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    out.resize(data.len().next_multiple_of(4), 0);
    out
}
#[test]
fn tall_texture_is_compact_and_budgeted_before_staging() -> Result<(), Error> {
    const PHYSICAL: u64 = 256 * 8192;
    let config = DeviceConfig {
        transfer: TransferLimits {
            baseline: 512,
            max_bytes: 64 << 20,
        },
        staging: StagingLimits {
            upload_bytes: 512 + PHYSICAL * 2,
            readback_bytes: PHYSICAL,
        },
        ..Default::default()
    };
    let mut d = GraphicsDevice::new(config)?;
    let id = d.gpu_texture(TextureDesc {
        size: [1, 8192],
        format: TextureFormat::R8Unorm,
        usage: TextureUsage::Sampled,
        samples: SampleCount::One,
    })?;
    let full = Rect::full([1, 8192]);
    let mut f = Frame::begin(&mut d)?;
    f.write_texture(id, &[1; 8192])?;
    f.patch_texture(id, full, &[2; 8192])?;
    assert!(matches!(
        f.patch_texture(id, full, &[3; 8192]),
        Err(Error::Graphics("physical upload staging capacity exceeded"))
    ));
    assert_eq!(f.ops.len(), 2);
    for op in &f.ops {
        assert!(matches!(op, Op::Copy(Copy::Texture {data, ..}) if data.len() == 8192));
    }
    assert!(f.submit().is_err());
    assert_eq!(d.stats().transient_sets, 0);
    let a = d.reserve_readback(8192)?;
    let b = d.reserve_readback(8192)?;
    let _ = d.frame(|f| {
        f.write_texture(id, &[1; 8192])?;
        for y in [0, 4096] {
            f.patch_texture(
                id,
                Rect {
                    x: 0,
                    y,
                    width: 1,
                    height: 4096,
                },
                &[2; 4096],
            )?;
        }
        f.download_region(id, full, a)
    })?;
    let stages = &d.flights[0].staging;
    assert_eq!(
        stages.iter().map(w::Buffer::size).sum::<u64>(),
        PHYSICAL * 2
    );
    assert!(
        stages
            .iter()
            .all(|b| b.usage().contains(w::BufferUsages::MAP_WRITE))
    );
    let mut bytes = [0; 8192];
    d.map_readback_wait(a, &mut bytes)?;
    assert_eq!(bytes, [2; 8192]);
    assert!(matches!(
        d.frame(|f| f.download_region(id, full, b)),
        Err(Error::Graphics("physical readback capacity exceeded"))
    ));
    assert!(matches!(
        d.resources.downloads.get(b.key())?.borrow().state,
        readback::State::Reserved
    ));
    d.release_readback(a)?;
    assert!(
        d.frame(|f| {
            f.download_region(id, full, b)?;
            Err(Error::InvalidDispatch)
        })
        .is_err()
    );
    assert_eq!(d.resources.readback_usage.get(), 0);
    let _ = d.frame(|f| f.download_region(id, full, b))?;
    d.release_readback(b)?;
    assert_eq!(d.resources.readback_usage.get(), PHYSICAL);
    d.completed(true)?;
    assert_eq!(d.resources.readback_usage.get(), 0);
    Ok(())
}

fn image(texture: &w::Texture, rect: Rect) -> w::TexelCopyTextureInfo<'_> {
    w::TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin: w::Origin3d {
            x: rect.x,
            y: rect.y,
            z: 0,
        },
        aspect: w::TextureAspect::All,
    }
}
fn region(buffer: &w::Buffer, pitch: u32, rows: u32) -> w::TexelCopyBufferInfo<'_> {
    w::TexelCopyBufferInfo {
        buffer,
        layout: w::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(pitch),
            rows_per_image: Some(rows),
        },
    }
}
impl Copy {
    pub fn encode(
        &self,
        encoder: &mut w::CommandEncoder,
        gpu: &Native,
        stages: &mut upload::Uploads<'_>,
    ) -> Result<(), Error> {
        match self {
            Self::Buffer {
                location,
                dst,
                offset,
                data,
            } => {
                let (stage, local) = stages.put(*location, data, None)?;
                encoder.copy_buffer_to_buffer(&stage, local, dst, *offset, data.len() as u64);
            }
            Self::Texture {
                location,
                dst,
                rect,
                data,
                pitch,
                rows,
            } => {
                let (stage, local) = stages.put(*location, data, Some((*pitch, *rows)))?;
                let mut input = region(&stage, *pitch, *rows);
                input.layout.offset = local;
                encoder.copy_buffer_to_texture(
                    input,
                    image(dst, *rect),
                    extent(rect.width, rect.height),
                );
            }
            Self::ReadBuffer {
                src,
                offset,
                dst,
                bytes,
            } => encoder.copy_buffer_to_buffer(
                src,
                *offset,
                &dst.borrow_mut().allocate(gpu)?,
                0,
                *bytes,
            ),
            Self::ReadTexture {
                src,
                rect,
                dst,
                pitch,
                rows,
            } => encoder.copy_texture_to_buffer(
                image(src, *rect),
                region(&dst.borrow_mut().allocate(gpu)?, *pitch, *rows),
                extent(rect.width, rect.height),
            ),
        }
        Ok(())
    }
}
/// Row lengths are measured in blocks. Copy APIs require a 256-byte pitch.
pub(crate) fn rows(format: TextureFormat, rect: Rect) -> Result<(u32, u32, u32), Error> {
    let f = pixel(format);
    let (bw, bh) = f.block_dimensions();
    let row = rect
        .width
        .div_ceil(bw)
        .checked_mul(f.block_copy_size(None).ok_or(Error::InvalidLimits)?)
        .ok_or(Error::InvalidLimits)?;
    let pitch = row
        .checked_next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT)
        .ok_or(Error::InvalidLimits)?;
    Ok((row, pitch, rect.height.div_ceil(bh)))
}
impl Frame<'_, '_> {
    pub(crate) fn upload_buffer(
        &mut self,
        id: GpuBufferId,
        offset: u32,
        data: &[u8],
    ) -> Result<(), Error> {
        let b = self.dev.resources.buffers.get(id.range().buffer)?;
        let max = b.stream.upload(offset, data)?;
        let raw = b.raw.clone();
        self.journal.record(&b.stream.contents, max);
        let location = self.charge(data.len(), (data.len() as u64).next_multiple_of(4))?;
        self.ops.push(Op::Copy(Copy::Buffer {
            location,
            dst: raw,
            offset: offset.into(),
            data: padded(data),
        }));
        Ok(())
    }
    pub(crate) fn upload_texture(
        &mut self,
        id: GpuTextureId,
        rect: Rect,
        data: &[u8],
    ) -> Result<(), Error> {
        let image = self.dev.resources.images.get(id.key())?;
        if backend::region_bytes(image.desc, rect)? as usize != data.len() {
            return Err(Error::Graphics("wrong tightly packed texture length"));
        }
        if rect != Rect::full(image.desc.size) {
            image.contents.value()?;
        }
        let format = image.desc.format;
        let mips = image.desc.usage == TextureUsage::Mipmapped;
        let raw = image.handle.texture.clone();
        self.journal.record(&image.contents, 0);
        let (_, pitch, rows) = rows(format, rect)?;
        let physical = u64::from(pitch)
            .checked_mul(u64::from(rows))
            .filter(|&n| n <= self.dev.gpu.limits.max_buffer_size && usize::try_from(n).is_ok())
            .ok_or(Error::InvalidLimits)?;
        let location = self.charge(data.len(), physical)?;
        self.ops.push(Op::Copy(Copy::Texture {
            dst: raw.clone(),
            rect,
            location,
            data: data.to_vec(),
            pitch,
            rows,
        }));
        if mips {
            self.ops.push(Op::Mipmap(raw, format));
        }
        Ok(())
    }
}
