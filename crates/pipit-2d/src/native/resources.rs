//! Backend-independent identifiers and upload/readback contracts. Registries
//! own CPU data, not GPU allocations. Never use slot indices as resource IDs.
use super::{
    BlendMode, Rect,
    arena::{Arena, Key},
    color::LinearRgba,
};

use std::sync::Arc;

mod capture;
pub use capture::{
    CaptureId, CaptureQueue, CaptureRequest, CaptureSource, CaptureState, CapturedFrame,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureId(Key);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MaterialId(Key);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeshId(Key);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureFormat {
    Rgba8UnormSrgb,
    Rgba8Unorm,
    R8Unorm,
    Bc7Unorm,
    Bc7UnormSrgb,
    Astc4x4Unorm,
    Astc4x4UnormSrgb,
}

impl TextureFormat {
    /// Side in texels and bytes per block. Edge blocks occupy their full size.
    pub fn block(self) -> (u32, usize) {
        match self {
            Self::R8Unorm => (1, 1),
            Self::Rgba8Unorm | Self::Rgba8UnormSrgb => (1, 4),
            _ => (4, 16),
        }
    }

    pub fn byte_len(self, size: [u32; 2]) -> Option<usize> {
        validate_size(size).ok()?;
        let (side, bytes) = self.block();
        let [x, y] = size.map(|n| n.div_ceil(side) as usize);
        Some(x * y * bytes)
    }

    pub fn srgb(self) -> bool {
        matches!(
            self,
            Self::Rgba8UnormSrgb | Self::Bc7UnormSrgb | Self::Astc4x4UnormSrgb
        )
    }

    /// Choose hardware decoding independently of the source bytes' encoding.
    pub fn sampling_format(self, decode: bool) -> Self {
        use TextureFormat::*;
        match self {
            R8Unorm => R8Unorm,
            Rgba8Unorm | Rgba8UnormSrgb => {
                if decode {
                    Rgba8UnormSrgb
                } else {
                    Rgba8Unorm
                }
            }
            Bc7Unorm | Bc7UnormSrgb => {
                if decode {
                    Bc7UnormSrgb
                } else {
                    Bc7Unorm
                }
            }
            Astc4x4Unorm | Astc4x4UnormSrgb => {
                if decode {
                    Astc4x4UnormSrgb
                } else {
                    Astc4x4Unorm
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SamplerFilter {
    Linear,
    /// Opt in for a standalone opaque or premultiplied RGBA page, never a packed atlas.
    Trilinear,
    #[default]
    Nearest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressMode {
    ClampToEdge,
    Repeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelRetention {
    ReleaseAfterUpload,
    KeepCpuReadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureDescriptor {
    pub size: [u32; 2],
    pub format: TextureFormat,
    pub filter: SamplerFilter,
    pub address_mode: AddressMode,
    pub retention: PixelRetention,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceError {
    InvalidId,
    InvalidRegion,
    InvalidLength,
    PixelsReleased,
    StaleUpload,
    InvalidTransition,
    MismatchedFrame,
}

fn validate_size(size: [u32; 2]) -> Result<(), ResourceError> {
    // The same physical limit as native camera targets bounds all byte counts
    // (including RGBA on 32-bit hosts).
    if Rect::full(size).fits(size) {
        Ok(())
    } else {
        Err(ResourceError::InvalidRegion)
    }
}

fn check_length([w, h]: [u32; 2], format: TextureFormat, data: &[u8]) -> Result<(), ResourceError> {
    if format.byte_len([w, h]) != Some(data.len()) {
        return Err(ResourceError::InvalidLength);
    }
    Ok(())
}

/// Captured when the backend reads pixels. A delayed completion cannot mark
/// later edits clean or release their backing storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadTicket {
    id: TextureId,
    revision: u64,
    generation: u64,
}

pub struct Texture {
    upload_epoch: u64,
    hardware_decode: bool,
    descriptor: TextureDescriptor,
    // Arc wraps the Vec header, not the slice: adopting a decoded page never moves its bytes.
    pixels: Option<Arc<Vec<u8>>>,
    dirty: Option<Rect>,
    revision: u64,
    pending: Option<UploadTicket>,
    uploaded: Option<u64>,
}

impl Texture {
    fn new(
        descriptor: TextureDescriptor,
        pixels: Arc<Vec<u8>>,
        hardware_decode: bool,
    ) -> Result<Self, ResourceError> {
        validate_size(descriptor.size)?;
        check_length(descriptor.size, descriptor.format, &pixels)?;
        Ok(Self {
            descriptor,
            hardware_decode: hardware_decode && descriptor.format != TextureFormat::R8Unorm,
            pixels: Some(pixels),
            dirty: Some(Rect::full(descriptor.size)),
            upload_epoch: 0,
            revision: 1,
            pending: None,
            uploaded: None,
        })
    }
    pub fn hardware_decode(&self) -> bool {
        self.hardware_decode
    }
    pub fn descriptor(&self) -> TextureDescriptor {
        self.descriptor
    }
    pub fn pixels(&self) -> Option<&[u8]> {
        self.pixels.as_deref().map(Vec::as_slice)
    }
    /// Bounding box of all changes since the last successful upload.
    pub fn dirty_rect(&self) -> Option<Rect> {
        self.dirty
    }
    /// Only a clean revision is considered resident.
    pub fn uploaded_generation(&self) -> Option<u64> {
        self.dirty.is_none().then_some(self.uploaded).flatten()
    }

    fn mark_dirty(&mut self, rect: Rect) {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("texture revisions exhausted");
        self.dirty = Some(match self.dirty {
            None => rect,
            Some(old) => {
                let x = rect.x.min(old.x);
                let y = rect.y.min(old.y);
                Rect {
                    x,
                    y,
                    width: (rect.x + rect.width).max(old.x + old.width) - x,
                    height: (rect.y + rect.height).max(old.y + old.height) - y,
                }
            }
        });
    }
}

#[derive(Default)]
pub struct TextureRegistry(Arena<Option<Texture>>, u64);

impl TextureRegistry {
    /// A deferred image can bind this texel until its atlas arrives. Unlike
    /// a solid quad it must leave the destination untouched under normal blending.
    pub fn placeholder(&mut self) -> Result<TextureId, ResourceError> {
        self.create(
            TextureDescriptor {
                size: [1; 2],
                format: TextureFormat::Rgba8Unorm,
                filter: SamplerFilter::default(),
                address_mode: AddressMode::ClampToEdge,
                retention: PixelRetention::KeepCpuReadable,
            },
            vec![0; 4],
        )
    }

    pub fn new() -> Self {
        Self::default()
    }
    /// Changes on every successful upload, even when the backend reuses a key.
    pub fn upload_epoch(&self) -> u64 {
        self.1
    }
    pub fn resident_at(&self, id: TextureId, epoch: u64) -> bool {
        self.get(id)
            .is_some_and(|t| t.uploaded_generation().is_some() && t.upload_epoch <= epoch)
    }
    pub fn create(
        &mut self,
        descriptor: TextureDescriptor,
        pixels: Vec<u8>,
    ) -> Result<TextureId, ResourceError> {
        self.create_sampled(descriptor, pixels, descriptor.format.srgb())
    }
    /// Decide from the device's sampler capabilities before retaining pixels.
    /// A malformed compressed payload is never silently accepted via fallback.
    pub fn create_with_fallback(
        &mut self,
        mut desc: TextureDescriptor,
        mut pixels: Vec<u8>,
        supported: bool,
        rgba: impl FnOnce() -> Vec<u8>,
    ) -> Result<TextureId, ResourceError> {
        validate_size(desc.size)?;
        check_length(desc.size, desc.format, &pixels)?;
        if desc.format.block().0 == 4 && !supported {
            desc.format = TextureFormat::Rgba8Unorm.sampling_format(desc.format.srgb());
            pixels = rgba();
        }
        self.create(desc, pixels)
    }
    pub fn create_sampled(
        &mut self,
        descriptor: TextureDescriptor,
        pixels: Vec<u8>,
        hardware_decode: bool,
    ) -> Result<TextureId, ResourceError> {
        self.create_shared(descriptor, Arc::new(pixels), hardware_decode)
    }
    /// Share storage, not revisions or upload tickets. Rect edits detach on write.
    pub fn create_shared(
        &mut self,
        descriptor: TextureDescriptor,
        pixels: Arc<Vec<u8>>,
        hardware_decode: bool,
    ) -> Result<TextureId, ResourceError> {
        let texture = Texture::new(descriptor, pixels, hardware_decode)?;
        Ok(TextureId(self.0.insert(Some(texture))))
    }
    /// Allocate a stable ID without a drawable texture. Until initialized, lookup
    /// and upload behave as for an unknown ID. Removal cancels the reservation.
    pub fn reserve(&mut self) -> TextureId {
        TextureId(self.0.insert(None))
    }
    pub fn initialize(
        &mut self,
        id: TextureId,
        descriptor: TextureDescriptor,
        pixels: Vec<u8>,
    ) -> Result<(), ResourceError> {
        let slot = self.0.get_mut(id.0).ok_or(ResourceError::InvalidId)?;
        if slot.is_some() {
            return Err(ResourceError::InvalidTransition);
        }
        *slot = Some(Texture::new(
            descriptor,
            Arc::new(pixels),
            descriptor.format.srgb(),
        )?);
        Ok(())
    }
    /// Stage a full revision in another registry. The source retains ownership
    /// until its own ticket commits, even if the destination submission fails.
    pub fn stage_from(
        &mut self,
        current: Option<TextureId>,
        source: &Texture,
    ) -> Result<TextureId, ResourceError> {
        let pixels = source
            .pixels
            .as_ref()
            .ok_or(ResourceError::PixelsReleased)?;
        let Some(id) = current else {
            return self.create_shared(source.descriptor, pixels.clone(), source.hardware_decode);
        };
        let target = self.texture_mut(id)?;
        if target.descriptor != source.descriptor
            || target.hardware_decode != source.hardware_decode
        {
            return Err(ResourceError::InvalidTransition);
        }
        target.pixels = Some(pixels.clone());
        target.mark_dirty(Rect::full(target.descriptor.size));
        Ok(id)
    }
    pub fn get(&self, id: TextureId) -> Option<&Texture> {
        self.0.get(id.0)?.as_ref()
    }
    pub fn remove(&mut self, id: TextureId) -> Option<Texture> {
        self.0.remove(id.0).flatten()
    }

    fn texture_mut(&mut self, id: TextureId) -> Result<&mut Texture, ResourceError> {
        self.0
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .ok_or(ResourceError::InvalidId)
    }

    /// Replaces the whole image, including after CPU eviction.
    pub fn update(&mut self, id: TextureId, pixels: Vec<u8>) -> Result<(), ResourceError> {
        let texture = self.texture_mut(id)?;
        let desc = texture.descriptor;
        check_length(desc.size, desc.format, &pixels)?;
        texture.pixels = Some(Arc::new(pixels));
        texture.mark_dirty(Rect::full(desc.size));
        Ok(())
    }

    /// Patch tightly packed rows. No state changes on invalid input.
    pub fn update_rect(
        &mut self,
        id: TextureId,
        rect: Rect,
        bytes: &[u8],
    ) -> Result<(), ResourceError> {
        let texture = self.texture_mut(id)?;
        let desc = texture.descriptor;
        if !rect.fits(desc.size) {
            return Err(ResourceError::InvalidRegion);
        }
        let (side, block) = desc.format.block();
        for (start, len, bound) in [
            (rect.x, rect.width, desc.size[0]),
            (rect.y, rect.height, desc.size[1]),
        ] {
            if !start.is_multiple_of(side) || (!len.is_multiple_of(side) && start + len != bound) {
                return Err(ResourceError::InvalidRegion);
            }
        }
        check_length([rect.width, rect.height], desc.format, bytes)?;
        let dst = texture
            .pixels
            .as_mut()
            .ok_or(ResourceError::PixelsReleased)?;
        let dst = Arc::make_mut(dst);
        let pitch = desc.size[0].div_ceil(side) as usize;
        for (row, src) in bytes
            .chunks_exact(rect.width.div_ceil(side) as usize * block)
            .enumerate()
        {
            let start =
                (((rect.y / side) as usize + row) * pitch + (rect.x / side) as usize) * block;
            dst[start..start + src.len()].copy_from_slice(src);
        }
        texture.mark_dirty(rect);
        Ok(())
    }

    /// Begin (or retry) upload of this revision. Generations are supplied by
    /// the host and may not go backwards, including across pixel edits.
    pub fn begin_upload(
        &mut self,
        id: TextureId,
        generation: u64,
    ) -> Result<UploadTicket, ResourceError> {
        let texture = self.texture_mut(id)?;
        if texture.pixels.is_none() {
            return Err(ResourceError::PixelsReleased);
        }
        let last = texture.pending.map(|t| t.generation).or(texture.uploaded);
        if last.is_some_and(|g| g > generation) {
            return Err(ResourceError::StaleUpload);
        }
        let ticket = UploadTicket {
            id,
            revision: texture.revision,
            generation,
        };
        texture.pending = Some(ticket);
        Ok(ticket)
    }

    pub fn finish_upload(&mut self, ticket: UploadTicket) -> Result<(), ResourceError> {
        let epoch = self
            .1
            .checked_add(1)
            .ok_or(ResourceError::InvalidTransition)?;
        let texture = self.texture_mut(ticket.id)?;
        if texture.pending != Some(ticket) || texture.revision != ticket.revision {
            return Err(ResourceError::StaleUpload);
        }
        texture.upload_epoch = epoch;
        texture.uploaded = Some(ticket.generation);
        texture.pending = None;
        texture.dirty = None;
        if texture.descriptor.retention == PixelRetention::ReleaseAfterUpload {
            texture.pixels = None;
        }
        self.1 = epoch;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn staged_pixels_survive_failed_submit_and_detach_only_on_edits() {
    for retention in [
        PixelRetention::ReleaseAfterUpload,
        PixelRetention::KeepCpuReadable,
    ] {
        let mut loader = TextureRegistry::new();
        let mut device = TextureRegistry::new();
        let desc = TextureDescriptor {
            size: [4; 2],
            format: TextureFormat::Astc4x4UnormSrgb,
            filter: SamplerFilter::Linear,
            address_mode: AddressMode::ClampToEdge,
            retention,
        };
        let data = vec![7; 16];
        let ptr = data.as_ptr();
        let src = loader.create_sampled(desc, data, false).unwrap();
        let _request = loader.begin_upload(src, 1).unwrap();
        let dst = device.stage_from(None, loader.get(src).unwrap()).unwrap();
        let failed = device.begin_upload(dst, 9).unwrap();
        // The backend returns an error without completing either ticket.
        for t in [loader.get(src).unwrap(), device.get(dst).unwrap()] {
            assert_eq!(t.pixels().unwrap().as_ptr(), ptr);
            assert_eq!(t.pixels().unwrap(), [7; 16]);
            assert!(t.dirty_rect().is_some());
            assert!(!t.hardware_decode());
        }
        let retry = loader.begin_upload(src, 1).unwrap();
        assert_eq!(
            device.stage_from(Some(dst), loader.get(src).unwrap()),
            Ok(dst)
        );
        assert_eq!(
            device.finish_upload(failed),
            Err(ResourceError::StaleUpload)
        );
        let submitted = device.begin_upload(dst, 9).unwrap();
        device.finish_upload(submitted).unwrap();
        assert_eq!(loader.get(src).unwrap().pixels().unwrap().as_ptr(), ptr);
        loader.finish_upload(retry).unwrap();
        let a = loader.get(src).unwrap();
        let b = device.get(dst).unwrap();
        if retention == PixelRetention::ReleaseAfterUpload {
            assert!(a.pixels().is_none() && b.pixels().is_none());
        } else {
            assert_eq!(a.pixels().unwrap().as_ptr(), ptr);
            assert_eq!(b.pixels().unwrap().as_ptr(), ptr);
            loader
                .update_rect(src, Rect::full(desc.size), &[8; 16])
                .unwrap();
            assert_eq!(loader.get(src).unwrap().pixels().unwrap(), [8; 16]);
            assert_eq!(b.pixels().unwrap(), [7; 16]);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material2dSpec {
    pub color: LinearRgba,
    pub texture: Option<TextureId>,
    pub blend: BlendMode,
    pub shader_key: u32,
    pub uniforms: [f32; 8],
}

impl Default for Material2dSpec {
    fn default() -> Self {
        Self {
            color: LinearRgba::WHITE,
            texture: None,
            blend: BlendMode::default(),
            shader_key: 0,
            uniforms: [0.; 8],
        }
    }
}

#[derive(Default)]
pub struct MaterialRegistry(Arena<Material2dSpec>);

impl MaterialRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn insert(&mut self, spec: Material2dSpec) -> MaterialId {
        MaterialId(self.0.insert(spec))
    }
    pub fn get(&self, id: MaterialId) -> Option<&Material2dSpec> {
        self.0.get(id.0)
    }
    pub fn get_mut(&mut self, id: MaterialId) -> Option<&mut Material2dSpec> {
        self.0.get_mut(id.0)
    }
    pub fn remove(&mut self, id: MaterialId) -> Option<Material2dSpec> {
        self.0.remove(id.0)
    }
}

/// The host defines the vertex/index representation.
pub struct MeshRegistry<T>(Arena<T>);

impl<T> Default for MeshRegistry<T> {
    fn default() -> Self {
        Self(Arena::default())
    }
}

impl<T> MeshRegistry<T> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn insert(&mut self, mesh: T) -> MeshId {
        MeshId(self.0.insert(mesh))
    }
    pub fn get(&self, id: MeshId) -> Option<&T> {
        self.0.get(id.0)
    }
    pub fn get_mut(&mut self, id: MeshId) -> Option<&mut T> {
        self.0.get_mut(id.0)
    }
    pub fn remove(&mut self, id: MeshId) -> Option<T> {
        self.0.remove(id.0)
    }
}
