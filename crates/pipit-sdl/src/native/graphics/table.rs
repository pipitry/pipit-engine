//! Device-local lookup by non-repeating generations. Tokens must fit the u32
//! IDs in borrowed commands. Never recycle a generation (even on a new device).
use super::{
    AddressMode, Buffer, BufferKind, Filter, GraphicsDevice, Owned, Sampler, Stream, TextureDesc,
    ffi,
};
use crate::graphics::state::Contents;
use crate::{BufferRange, Error};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
};

// Only locally minted generations are inserted. Spread adjacent IDs across
// the high discriminator bits as well as the low bucket bits.
#[derive(Default)]
struct GenerationHash(u64);
impl Hasher for GenerationHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write_u32(&mut self, key: u32) {
        self.0 = u64::from(key).wrapping_mul(0x9e3779b97f4a7c15);
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(b);
        }
    }
}

pub(super) struct Table<T>(HashMap<u32, T, BuildHasherDefault<GenerationHash>>);

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self(HashMap::default())
    }
}

const UNKNOWN: Error = Error::Graphics("foreign, expired or wrong-kind GPU handle");

impl<T> Table<T> {
    pub fn insert(&mut self, value: T) -> Result<u32, Error> {
        static GENERATION: AtomicU32 = AtomicU32::new(1);
        let key = GENERATION
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| Error::Graphics("GPU handle generations exhausted"))?;
        self.0.insert(key, value);
        Ok(key)
    }

    pub fn get(&self, key: u32) -> Result<&T, Error> {
        self.0.get(&key).ok_or(UNKNOWN)
    }

    pub fn get_mut(&mut self, key: u32) -> Result<&mut T, Error> {
        self.0.get_mut(&key).ok_or(UNKNOWN)
    }

    pub fn release(&mut self, key: u32) -> Result<(), Error> {
        self.0.remove(&key).map(drop).ok_or(UNKNOWN)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuBufferId(BufferRange);

impl GpuBufferId {
    pub fn range(self) -> BufferRange {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuTextureId(u32);

impl GpuTextureId {
    pub fn key(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuSamplerId(u32);

impl GpuSamplerId {
    pub fn key(self) -> u32 {
        self.0
    }
}

pub(super) struct Surface {
    pub handle: Owned<ffi::Texture>,
    pub desc: TextureDesc,
    pub contents: Contents,
}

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
        let buffer = self.resources.buffers.insert(buf)?;
        Ok(GpuBufferId(BufferRange {
            buffer,
            capacity: bytes,
            offset: 0,
            bytes,
        }))
    }

    pub fn gpu_texture(&mut self, desc: TextureDesc) -> Result<GpuTextureId, Error> {
        let handle = self.create_texture(desc)?;
        let image = Surface {
            handle,
            desc,
            contents: Contents::default(),
        };
        self.resources.textures.insert(image).map(GpuTextureId)
    }

    pub fn gpu_sampler(
        &mut self,
        filter: Filter,
        address: AddressMode,
    ) -> Result<GpuSamplerId, Error> {
        let sampler = self.addressed_sampler(filter, address)?;
        self.resources.samplers.insert(sampler).map(GpuSamplerId)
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
