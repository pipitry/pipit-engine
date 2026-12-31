use super::*;
use capabilities::extent;

pub(crate) enum Copy {
    Buffer {
        dst: w::Buffer,
        offset: u64,
        data: Vec<u8>,
    },
    Texture {
        dst: w::Texture,
        rect: Rect,
        data: Vec<u8>,
        pitch: u32,
        rows: u32,
    },
    ReadBuffer {
        src: w::Buffer,
        offset: u64,
        dst: w::Buffer,
        bytes: u64,
    },
    ReadTexture {
        src: w::Texture,
        rect: Rect,
        dst: w::Buffer,
        pitch: u32,
        rows: u32,
    },
}
pub(crate) fn padded(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    out.resize(data.len().next_multiple_of(4), 0);
    out
}
pub(crate) fn staging(gpu: &Native, data: &[u8]) -> Result<w::Buffer, Error> {
    let buffer = gpu.buffer(data.len() as u64, w::BufferUsages::COPY_SRC, true)?;
    {
        let mut map = buffer
            .get_mapped_range_mut(..)
            .map_err(|e| driver("map upload", e))?;
        map.copy_from_slice(data);
    }
    buffer.unmap();
    Ok(buffer)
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
        stages: &mut upload::Uploads<'_>,
    ) -> Result<(), Error> {
        match self {
            Self::Buffer { dst, offset, data } => {
                let (stage, local) = stages.put(data)?;
                encoder.copy_buffer_to_buffer(&stage, local, dst, *offset, data.len() as u64);
            }
            Self::Texture {
                dst,
                rect,
                data,
                pitch,
                rows,
            } => {
                let (stage, local) = stages.put(data)?;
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
            } => encoder.copy_buffer_to_buffer(src, *offset, dst, 0, *bytes),
            Self::ReadTexture {
                src,
                rect,
                dst,
                pitch,
                rows,
            } => encoder.copy_texture_to_buffer(
                image(src, *rect),
                region(dst, *pitch, *rows),
                extent(rect.width, rect.height),
            ),
        }
        Ok(())
    }
}
/// Row lengths are measured in blocks. Copy APIs require a 256-byte pitch.
pub(crate) fn rows(format: TextureFormat, rect: Rect) -> (u32, u32, u32) {
    let f = pixel(format);
    let (bw, bh) = f.block_dimensions();
    let row = rect.width.div_ceil(bw) * f.block_copy_size(None).unwrap_or(4);
    (
        row,
        row.next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT),
        rect.height.div_ceil(bh),
    )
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
        self.charge(data.len() as u32, true)?;
        self.ops.push(Op::Copy(Copy::Buffer {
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
        let (row, pitch, rows) = rows(format, rect);
        let mut physical = vec![0; pitch as usize * rows as usize];
        for (src, dst) in data
            .chunks_exact(row as usize)
            .zip(physical.chunks_exact_mut(pitch as usize))
        {
            dst[..row as usize].copy_from_slice(src);
        }
        self.charge(data.len() as u32, true)?;
        self.ops.push(Op::Copy(Copy::Texture {
            dst: raw.clone(),
            rect,
            data: physical,
            pitch,
            rows,
        }));
        if mips {
            self.ops.push(Op::Mipmap(raw, format));
        }
        Ok(())
    }
}
