//! One shader stage per package. No file I/O, driver, compiler or FFI.
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod format;
mod payload;
#[cfg(feature = "portable")]
pub mod portable;

#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "encode"))]
pub use format::encode;
pub use format::{MAGIC, MAGIC_V2, MAX_BYTES, Shader};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Stage {
    Vertex = 1,
    Fragment = 2,
    Compute = 3,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[repr(u32)]
pub enum Format {
    SpirV = 1,
    Msl = 2,
    Dxil = 3,
    Wgsl = 4,
}

/// SPIR-V retains the source entry. Cross-compiled targets have a stable
/// exported name even when the source name is a target-language keyword.
pub const CROSS_ENTRY: &str = "pipit_main";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Payload<'a> {
    pub format: Format,
    pub entry: &'a str,
    /// Includes the single trailing NUL for MSL only.
    pub code: &'a [u8],
}

/// Physical order within the read, write and uniform descriptor sets.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[repr(u32)]
pub enum Kind {
    Sampler = 1,
    ReadTexture = 2,
    ReadBuffer = 3,
    WriteTexture = 4,
    WriteBuffer = 5,
    Uniform = 6,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Binding {
    pub kind: Kind,
    /// Dense, zero-based slot within this kind, not a Vulkan binding.
    pub slot: u32,
    /// Uniform block size, storage element stride, or zero for textures.
    pub bytes: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Location {
    /// SPIR-V descriptor set / DXIL register space.
    pub set: u32,
    /// SPIR-V binding / DXIL register number.
    pub binding: u32,
    /// Buffer or texture index; sampled textures use the same sampler index.
    pub metal: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layout {
    stage: Stage,
    workgroup: [u32; 3],
    bindings: Vec<Binding>,
}

const MAX_BINDINGS: usize = 64;

impl Layout {
    /// Bindings must be in (kind, slot) order. Graphics stages have no
    /// workgroup; compute uses literal, nonzero dimensions.
    pub fn new(
        stage: Stage,
        workgroup: [u32; 3],
        bindings: Vec<Binding>,
    ) -> Result<Self, &'static str> {
        let valid_group = match stage {
            Stage::Compute => {
                !workgroup.contains(&0)
                    && workgroup
                        .into_iter()
                        .try_fold(1u32, u32::checked_mul)
                        .is_some_and(|n| n <= 1024)
            }
            _ => workgroup == [0; 3],
        };
        if !valid_group || bindings.len() > MAX_BINDINGS {
            return Err("invalid workgroup or resource count");
        }
        let mut previous = None;
        let mut next_slot = 0;
        for &Binding { kind, slot, bytes } in &bindings {
            if previous != Some(kind) {
                if previous > Some(kind) {
                    return Err("unordered resource kinds");
                }
                previous = Some(kind);
                next_slot = 0;
            }
            if slot != next_slot {
                return Err("duplicate or non-contiguous resource slot");
            }
            next_slot += 1;
            let limit = match kind {
                Kind::Sampler => 16,
                Kind::Uniform => 4,
                _ => 8,
            };
            if slot >= limit
                || (matches!(kind, Kind::WriteTexture | Kind::WriteBuffer)
                    && stage != Stage::Compute)
            {
                return Err("resource not supported for this stage or slot");
            }
            let valid_size = match kind {
                Kind::Uniform => bytes != 0 && bytes.is_multiple_of(16),
                Kind::ReadBuffer | Kind::WriteBuffer => bytes != 0 && bytes.is_multiple_of(4),
                _ => bytes == 0,
            };
            if !valid_size {
                return Err("invalid block size or storage stride");
            }
        }
        Ok(Self {
            stage,
            workgroup,
            bindings,
        })
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn workgroup(&self) -> [u32; 3] {
        self.workgroup
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn count(&self, kind: Kind) -> u32 {
        self.bindings.iter().filter(|b| b.kind == kind).count() as u32
    }

    /// Same order as `bindings()`. This is also the offline compiler's
    /// single source of truth for descriptor checks and Metal remapping.
    pub fn locations(&self) -> impl Iterator<Item = Location> {
        use Kind::*;
        let read = if self.stage == Stage::Fragment { 2 } else { 0 };
        let uniform = if self.stage == Stage::Compute {
            2
        } else {
            read + 1
        };
        let sampled = self.count(Sampler);
        let textures = sampled + self.count(ReadTexture);
        let uniforms = self.count(Uniform);
        let writes = self.count(WriteTexture);
        let buffers = uniforms + self.count(ReadBuffer);
        self.bindings.iter().map(move |b| {
            let (set, base, metal) = match b.kind {
                Sampler => (read, 0, 0),
                ReadTexture => (read, sampled, sampled),
                ReadBuffer => (read, textures, uniforms),
                WriteTexture => (1, 0, textures),
                WriteBuffer => (1, writes, buffers),
                Uniform => (uniform, 0, 0),
            };
            Location {
                set,
                binding: base + b.slot,
                metal: metal + b.slot,
            }
        })
    }
}
