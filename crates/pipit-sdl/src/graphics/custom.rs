//! Borrowed extension pass. No device access, allocation or trait objects.
use super::{Blend, Program, Scissor};
use crate::{
    BufferRange, ComputeBinding, Error, Format, Payload, Resource, compute::check_bindings,
};

/// Graphics layouts only permit read-only resources and uniforms.
pub type DrawBinding<'a> = ComputeBinding<'a>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexFormat {
    U16,
    U32,
}

impl IndexFormat {
    pub(crate) fn width(self) -> u32 {
        match self {
            Self::U16 => 2,
            Self::U32 => 4,
        }
    }
    pub(crate) fn maximum(self, bytes: &[u8]) -> Result<u32, Error> {
        match self {
            IndexFormat::U16 => bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&v| u32::from(u16::from_ne_bytes(v)))
                .max(),
            IndexFormat::U32 => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&v| u32::from_ne_bytes(v))
                .max(),
        }
        .ok_or(Error::Graphics("empty index stream"))
    }
}

/// Immutable, native-endian indices. Scan only when creating or replacing the
/// stream, not when reusing it in successive passes.
#[derive(Clone, Copy, Debug)]
pub struct IndexStream<'a> {
    format: IndexFormat,
    bytes: &'a [u8],
    max_index: u32,
    range: Option<BufferRange>,
}

impl<'a> IndexStream<'a> {
    /// Anonymous CPU indices, with no host buffer ID.
    pub fn new(
        data: &'a [u8],
        offset: u32,
        count: u32,
        format: IndexFormat,
    ) -> Result<Self, Error> {
        let width = format.width();
        let invalid = Error::Graphics("invalid index offset or count");
        if !offset.is_multiple_of(width) || count == 0 {
            return Err(invalid);
        }
        let bytes = count
            .checked_mul(width)
            .and_then(|len| offset.checked_add(len))
            .and_then(|end| data.get(offset as usize..end as usize))
            .ok_or(invalid)?;
        let max_index = format.maximum(bytes)?;
        Ok(Self {
            format,
            bytes,
            max_index,
            range: None,
        })
    }

    /// Named indices. `data` mirrors the complete buffer at submission time.
    pub fn from_buffer(
        data: &'a [u8],
        range: BufferRange,
        format: IndexFormat,
    ) -> Result<Self, Error> {
        if data.len() != range.capacity as usize || !range.fits(format.width()) {
            return Err(Error::Graphics("invalid index buffer range"));
        }
        let mut stream = Self::new(data, range.offset, range.bytes / format.width(), format)?;
        stream.range = Some(range);
        Ok(stream)
    }

    pub fn buffer_range(self) -> Option<BufferRange> {
        self.range
    }

    pub fn index_format(self) -> IndexFormat {
        self.format
    }
    pub fn bytes(self) -> &'a [u8] {
        self.bytes
    }
}

/// One command. Offsets are bytes; indices are relative to the vertex range.
/// Without indices, draw every vertex in the range. Instance IDs can be used
/// without an instance buffer by setting `instance_stride` to zero.
#[derive(Clone, Copy, Debug)]
pub struct DrawStream<'a> {
    pub vertices: BufferRange,
    pub vertex_stride: u32,
    pub indices: Option<IndexStream<'a>>,
    pub instances: Option<BufferRange>,
    pub instance_stride: u32,
    pub instance_count: u32,
    pub scissor: Scissor,
}

fn records(range: BufferRange, stride: u32) -> Result<u32, Error> {
    if stride == 0 || !stride.is_multiple_of(4) || !range.fits(stride) {
        return Err(Error::Graphics("invalid stream stride or range"));
    }
    Ok(range.bytes / stride)
}

// Clone only borrowed slice/array iterators. Compare each pair once without
// building a resource table on the submission path.
fn check_capacities(mut ranges: impl Iterator<Item = BufferRange> + Clone) -> Result<(), Error> {
    while let Some(current) = ranges.next() {
        if ranges
            .clone()
            .any(|other| current.buffer == other.buffer && current.capacity != other.capacity)
        {
            return Err(Error::Graphics("inconsistent buffer capacity"));
        }
    }
    Ok(())
}

impl DrawStream<'_> {
    /// Zero stride reserves the zero-capacity, unnamed range for a logical
    /// vertex count. It never enters the resource table or binds a buffer.
    pub fn procedural(vertex_count: u32, instance_count: u32, scissor: Scissor) -> Self {
        Self {
            vertices: BufferRange {
                buffer: 0,
                offset: 0,
                capacity: 0,
                bytes: vertex_count,
            },
            vertex_stride: 0,
            indices: None,
            instances: None,
            instance_stride: 0,
            instance_count,
            scissor,
        }
    }

    pub fn vertex_count(&self) -> Result<u32, Error> {
        let v = self.vertices;
        if self.vertex_stride == 0 && (v.buffer, v.capacity, v.offset) == (0, 0, 0) && v.bytes > 0 {
            return Ok(v.bytes);
        }
        records(v, self.vertex_stride)
    }

    fn buffers(&self) -> impl Iterator<Item = BufferRange> + Clone + use<> {
        [
            (self.vertex_stride != 0).then_some(self.vertices),
            self.instances,
            self.indices.and_then(IndexStream::buffer_range),
        ]
        .into_iter()
        .flatten()
    }

    pub fn validate(&self, size: [u32; 2]) -> Result<(), Error> {
        check_capacities(self.buffers())?;
        self.validate_bounds(size)
    }

    fn validate_bounds(&self, size: [u32; 2]) -> Result<(), Error> {
        self.scissor.validate(size)?;
        let vertices = self.vertex_count()?;
        if self
            .indices
            .is_some_and(|stream| stream.max_index >= vertices)
        {
            return Err(Error::Graphics("index outside vertex range"));
        }
        let valid = match self.instances {
            None => self.instance_stride == 0,
            Some(range) => records(range, self.instance_stride)? >= self.instance_count,
        };
        if !valid || self.instance_count == 0 {
            return Err(Error::Graphics("invalid instance range"));
        }
        Ok(())
    }
}

/// A backend may consume the slices directly after successful validation.
/// It owns the target, resource tables, vertex attributes and device limits.
#[derive(Clone, Copy)]
pub struct CustomDrawPass<'a> {
    pub program: &'a Program<'a>,
    pub vertex: &'a [DrawBinding<'a>],
    pub fragment: &'a [DrawBinding<'a>],
    pub blend: Blend,
    pub size: [u32; 2],
    pub draws: &'a [DrawStream<'a>],
}

impl<'a> CustomDrawPass<'a> {
    pub fn validate(&self, supported: &[Format]) -> Result<[Payload<'a>; 2], Error> {
        let payloads = self.program.select(supported)?;
        let bindings = self
            .vertex
            .iter()
            .chain(self.fragment)
            .filter_map(|b| match b.resource {
                Resource::ReadBuffer(range) | Resource::WriteBuffer(range) => Some(range),
                _ => None,
            });
        check_capacities(bindings.chain(self.draws.iter().flat_map(DrawStream::buffers)))?;
        check_bindings(self.program.vertex.layout, self.vertex)?;
        check_bindings(self.program.fragment.layout, self.fragment)?;
        Scissor::full(self.size).validate(self.size)?;
        for draw in self.draws {
            draw.validate_bounds(self.size)?;
        }
        Ok(payloads)
    }
}
