//! The SDL resources pinned by each submitted frame.
use super::{
    AddressMode, Buffer, BufferKind, Filter, GraphicsDevice, Owned, Sampler, Stream, TextureDesc,
    ffi,
};
use crate::graphics::state::Contents;
use crate::{BufferRange, Error};
use pipit_gpu::{GpuBufferId, GpuSamplerId, GpuTextureId, backend::Table};

pub(super) type Surface = pipit_gpu::backend::Surface<Owned<ffi::Texture>>;

#[derive(Default)]
pub(super) struct Resources<'id> {
    pub downloads: Table<super::transfer::Download>,
    pub compute: Table<super::dispatch::Compute>,
    pub custom: Table<super::custom::Custom<'id>>,
    pub buffers: Table<Buffer<'id>>,
    pub textures: Table<Surface>,
    pub samplers: Table<Sampler<'id>>,
}

impl<'id> Resources<'id> {
    pub fn buffer(&self, range: BufferRange) -> Result<&Buffer<'id>, Error> {
        let buf = self.buffers.get(range.buffer)?;
        if range.capacity != buf.stream.bytes || !range.fits(1) {
            return Err(Error::Graphics("buffer range outside actual capacity"));
        }
        Ok(buf)
    }
}

impl GraphicsDevice<'_> {
    pub fn gpu_buffer(&mut self, kind: BufferKind, bytes: u32) -> Result<GpuBufferId, Error> {
        let buf = self.create_buffer(Stream::aligned(kind, bytes, 4)?)?;
        self.resources.buffers.insert_buffer(buf, bytes)
    }

    pub fn gpu_texture(&mut self, desc: TextureDesc) -> Result<GpuTextureId, Error> {
        let handle = self.create_texture(desc)?;
        let image = Surface {
            handle,
            desc,
            contents: Contents::default(),
        };
        self.resources.textures.insert_texture(image)
    }

    pub fn gpu_sampler(
        &mut self,
        filter: Filter,
        address: AddressMode,
    ) -> Result<GpuSamplerId, Error> {
        let sampler = self.addressed_sampler(filter, address)?;
        self.resources.samplers.insert_sampler(sampler)
    }

    pub fn release_buffer(&mut self, id: GpuBufferId) -> Result<(), Error> {
        self.resources.buffers.release(id.range().buffer)
    }

    pub fn release_texture(&mut self, id: GpuTextureId) -> Result<(), Error> {
        self.resources.textures.release(id.key())
    }

    pub fn release_sampler(&mut self, id: GpuSamplerId) -> Result<(), Error> {
        self.resources.samplers.release(id.key())
    }
}
