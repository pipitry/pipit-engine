//! Device-independent contracts. Only package parsing allocates.
#![forbid(unsafe_code)]

use crate::{Error, FORMATS, Format, Kind, Layout, Payload, Shader, Stage, TextureFormat};

#[derive(Debug)]
pub struct ComputeKernel<'a> {
    shader: Shader<'a>,
}

impl<'a> ComputeKernel<'a> {
    /// Compare with an independent host ABI, including the literal local size.
    pub fn parse(bytes: &'a [u8], entry: &str, expected: &Layout) -> Result<Self, Error> {
        check_group(expected)?;
        let shader = Shader::from_bytes(bytes).map_err(Error::Shader)?;
        shader
            .select(entry, expected, &FORMATS)
            .map_err(Error::Shader)?;
        Ok(Self { shader })
    }

    pub fn layout(&self) -> &Layout {
        self.shader.layout()
    }

    pub fn select(&self, supported: &[Format]) -> Result<Payload<'a>, Error> {
        self.shader
            .select(self.shader.entry(), self.layout(), supported)
            .map_err(Error::Shader)
    }

    pub fn validate(&self, dispatch: &ComputeDispatch<'_>) -> Result<(), Error> {
        dispatch.validate(self.layout())
    }
}

fn check_group(layout: &Layout) -> Result<(), Error> {
    let [x, y, z] = layout.workgroup();
    if layout.stage() != Stage::Compute
        || !matches!([x, y, z], [1..=256, 1..=256, 1..=64])
        || x * y * z > 256
    {
        return Err(Error::Shader("unsupported compute workgroup"));
    }
    Ok(())
}

/// A byte window in a host resource table. Capacity describes the whole buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferRange {
    pub buffer: u32,
    pub capacity: u32,
    pub offset: u32,
    pub bytes: u32,
}

impl BufferRange {
    pub fn fits(self, stride: u32) -> bool {
        self.bytes != 0
            && self.bytes.is_multiple_of(stride)
            && self.offset.is_multiple_of(stride)
            && self.bytes <= self.capacity.saturating_sub(self.offset)
    }
}

/// IDs are host table indices, not driver handles. Buffer, texture and sampler
/// tables are distinct; the backend must resolve IDs and verify actual usage.
#[derive(Clone, Copy, Debug)]
pub enum Resource<'a> {
    Sampled { texture: u32, sampler: u32 },
    ReadTexture(u32),
    ReadBuffer(BufferRange),
    WriteTexture(u32),
    WriteBuffer(BufferRange),
    Uniform(&'a [u8]),
}

impl Resource<'_> {
    fn matches(self, kind: Kind, bytes: u32) -> bool {
        match (self, kind) {
            (Self::Sampled { .. }, Kind::Sampler)
            | (Self::ReadTexture(_), Kind::ReadTexture)
            | (Self::WriteTexture(_), Kind::WriteTexture) => true,
            (Self::ReadBuffer(range), Kind::ReadBuffer)
            | (Self::WriteBuffer(range), Kind::WriteBuffer) => range.fits(bytes),
            (Self::Uniform(data), Kind::Uniform) => data.len() == bytes as usize,
            _ => false,
        }
    }

    // Called in PSHD order, so any writes follow all reads.
    fn conflicts(self, previous: Self) -> bool {
        use Resource::*;
        match (self, previous) {
            (WriteTexture(a), Sampled { texture: b, .. } | ReadTexture(b) | WriteTexture(b)) => {
                a == b
            }
            (WriteBuffer(a), ReadBuffer(b) | WriteBuffer(b)) => {
                a.buffer == b.buffer
                    && (a.capacity != b.capacity
                        || (a.offset < b.offset + b.bytes && b.offset < a.offset + a.bytes))
            }
            (ReadBuffer(a), ReadBuffer(b)) => a.buffer == b.buffer && a.capacity != b.capacity,
            _ => false,
        }
    }
}

/// One slot per entry, in the exact order of `Layout::bindings()`.
#[derive(Clone, Copy, Debug)]
pub struct ComputeBinding<'a> {
    pub slot: u32,
    pub resource: Resource<'a>,
}

pub fn check_bindings(layout: &Layout, bindings: &[ComputeBinding<'_>]) -> Result<(), Error> {
    if layout.bindings().len() != bindings.len() {
        return Err(Error::Shader("missing or excess bindings"));
    }
    for (i, (abi, bound)) in layout.bindings().iter().zip(bindings).enumerate() {
        if abi.slot != bound.slot || !bound.resource.matches(abi.kind, abi.bytes) {
            return Err(Error::Shader("binding slot, type or byte range mismatch"));
        }
        if matches!(
            bound.resource,
            Resource::ReadBuffer(_) | Resource::WriteBuffer(_) | Resource::WriteTexture(_)
        ) && bindings[..i]
            .iter()
            .any(|b| bound.resource.conflicts(b.resource))
        {
            return Err(Error::Shader("conflicting resource bindings"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub struct ComputeDispatch<'a> {
    /// Number of groups, not threads. The portable cap is 65535 per axis.
    pub groups: [u32; 3],
    pub bindings: &'a [ComputeBinding<'a>],
}

impl ComputeDispatch<'_> {
    /// Checks the supplied ranges, not shader-dependent indexing into them.
    pub fn validate(&self, layout: &Layout) -> Result<(), Error> {
        self.validate_grid(layout)?;
        check_bindings(layout, self.bindings)
    }

    pub fn validate_grid(&self, layout: &Layout) -> Result<(), Error> {
        check_group(layout)?;
        if !self.groups.iter().all(|n| (1..=65535).contains(n)) {
            return Err(Error::InvalidDispatch);
        }
        Ok(())
    }
}

/// Host ABI for a typed storage image. `slot` is local to `Kind::WriteTexture`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteTextureFormat {
    pub slot: u32,
    pub format: TextureFormat,
}

pub type Formats = [Option<TextureFormat>; 8];

pub fn write_formats(
    layout: &Layout,
    declarations: &[WriteTextureFormat],
) -> Result<Formats, Error> {
    // PSHD guarantees dense, zero-based slots within each kind.
    let count = layout.count(Kind::WriteTexture);
    let mut formats = [None; 8];
    for &WriteTextureFormat { slot, format } in declarations {
        if slot >= count {
            return Err(Error::Shader("unknown write texture slot"));
        }
        if !format.supports_storage() {
            return Err(Error::Shader("unsupported write texture format"));
        }
        if formats[slot as usize].replace(format).is_some() {
            return Err(Error::Shader("duplicate write texture slot"));
        }
    }
    if declarations.len() != count as usize {
        return Err(Error::Shader("missing write texture format"));
    }
    Ok(formats)
}

pub fn check_uniforms(layout: &Layout) -> Result<(), Error> {
    if layout
        .bindings()
        .iter()
        .any(|b| b.kind == Kind::Uniform && b.bytes > 16384)
    {
        return Err(Error::Shader("uniform exceeds 16 KiB"));
    }
    Ok(())
}
