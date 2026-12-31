//! A single generation source for all tables, types and backends.
use crate::{BufferRange, Error, Program};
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

pub struct Table<T>(HashMap<u32, T, BuildHasherDefault<GenerationHash>>);

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self(HashMap::default())
    }
}

const UNKNOWN: Error = Error::Graphics("foreign, expired or wrong-kind GPU handle");

impl<T> Table<T> {
    pub fn insert_buffer(&mut self, value: T, bytes: u32) -> Result<GpuBufferId, Error> {
        let buffer = self.insert(value)?;
        Ok(GpuBufferId(BufferRange {
            buffer,
            capacity: bytes,
            offset: 0,
            bytes,
        }))
    }
    pub fn insert_texture(&mut self, value: T) -> Result<GpuTextureId, Error> {
        self.insert(value).map(GpuTextureId)
    }
    pub fn insert_sampler(&mut self, value: T) -> Result<GpuSamplerId, Error> {
        self.insert(value).map(GpuSamplerId)
    }
    pub fn insert_compute(&mut self, value: T) -> Result<ComputePipelineId, Error> {
        self.insert(value).map(ComputePipelineId)
    }
    pub fn insert_custom<'p>(
        &mut self,
        value: T,
        program: &'p Program<'p>,
    ) -> Result<CustomPipelineId<'p>, Error> {
        Ok(CustomPipelineId {
            key: self.insert(value)?,
            program,
        })
    }
    pub fn insert_readback(&mut self, value: T) -> Result<ReadbackId, Error> {
        self.insert(value).map(ReadbackId)
    }

    fn insert(&mut self, value: T) -> Result<u32, Error> {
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

/// Retains an immutable borrow of the registered program so pointer equality
/// cannot be fooled by a different package occupying the same address later.
#[derive(Clone, Copy)]
pub struct CustomPipelineId<'p> {
    key: u32,
    program: &'p Program<'p>,
}

impl CustomPipelineId<'_> {
    pub fn key(self) -> u32 {
        self.key
    }
    pub fn matches(self, program: &Program<'_>) -> bool {
        std::ptr::eq(self.program, program)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComputePipelineId(u32);
impl ComputePipelineId {
    pub fn key(self) -> u32 {
        self.0
    }
}

/// Single-use download slot. Mapping is possible only after a committed fence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadbackId(u32);
impl ReadbackId {
    pub fn key(self) -> u32 {
        self.0
    }
}
