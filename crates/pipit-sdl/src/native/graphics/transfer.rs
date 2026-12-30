use super::{
    Brand, Buffer, Device, GpuBufferId, GpuTextureId, GraphicsDevice, Texture2D, ffi,
    table::Resources,
};
use crate::graphics::{Rect, queue::Transaction};
use crate::native::Mapping;
use crate::sdl::success;
use crate::{BufferRange, Error, Receipt};
use std::rc::Rc;

/// Commands are submitted only if the callback and every operation succeeded.
///
/// ```compile_fail,E0308
/// use pipit_sdl::graphics::*;
/// fn shared<'d>(frame: &mut Frame<'_, 'd>, image: &Texture2D<'d>) {
///     frame.upload_texture(image, Rect::full([1,1]), &[0]);
/// }
/// ```
/// ```compile_fail,E0308
/// use pipit_sdl::graphics::*;
/// fn shared<'d>(frame: &mut Frame<'_, 'd>, buffer: &Buffer<'d>) {
///     frame.upload_buffer(buffer, 0, &[0;16]);
/// }
/// ```
pub struct Frame<'a, 'id> {
    pub(super) resources: &'a Resources<'id>,
    // Drop the pass before cancelling the transaction, also on unwind.
    pub(super) active: Option<super::custom::OpenPass>,
    pub(super) copy: Option<Copy>,
    pub(super) tx: Transaction<'a, Rc<Device>>,
    pub(super) brand: Brand<'id>,
}

impl<'id> GraphicsDevice<'id> {
    pub(super) fn begin_frame(&mut self) -> Result<Frame<'_, 'id>, Error> {
        Ok(Frame {
            resources: &self.resources,
            active: None,
            copy: None,
            tx: self.queue.begin()?,
            brand: self.brand,
        })
    }
    pub fn frame(
        &mut self,
        record: impl FnOnce(&mut Frame<'_, 'id>) -> Result<(), Error>,
    ) -> Result<Receipt, Error> {
        let mut frame = self.begin_frame()?;
        record(&mut frame)?;
        frame.end_pass();
        frame.tx.submit()
    }

    /// Synchronous tightly packed readback into caller storage. A separate
    /// transaction: no hidden readback, CPU allocation or wait on static frames.
    pub fn read_pixels(&mut self, image: &Texture2D<'id>, dst: &mut [u8]) -> Result<(), Error> {
        image.image.contents.value()?;
        let rect = Rect::full(image.size());
        let bytes = rect.bytes(image.size(), image.kind())?;
        self.download(CopyTarget::Image(image.handle.raw(), rect), bytes, dst)
    }

    pub fn read_texture(&mut self, id: GpuTextureId, dst: &mut [u8]) -> Result<(), Error> {
        let img = self.resources.textures.get(id.key())?;
        img.contents.value()?;
        let src = CopyTarget::Image(img.handle.raw(), Rect::full(img.desc.size));
        self.download(src, img.desc.transfer_bytes()?, dst)
    }

    /// Byte-exact range readback. Only copy operations, not shader bindings,
    /// support arbitrary storage buffer offsets.
    pub fn read_buffer(&mut self, range: BufferRange, dst: &mut [u8]) -> Result<(), Error> {
        let buf = self.resources.buffer(range)?;
        buf.stream.contents.value()?;
        self.download(
            CopyTarget::Buffer(buf.handle.raw(), range.offset),
            range.bytes,
            dst,
        )
    }

    fn download(&mut self, src: CopyTarget, bytes: u32, dst: &mut [u8]) -> Result<(), Error> {
        if dst.len() != bytes as usize {
            return Err(Error::Graphics("wrong readback length"));
        }
        // SAFETY: bounded, initialized resource; the queue waits for the
        // dedicated download fence before exposing exactly these bytes.
        self.queue.download(
            bytes,
            |cmd, set| src.copy(cmd.0.as_ptr(), set.download()?.raw(), 0, bytes, true),
            |set| unsafe { set.download()?.transfer(0, Mapping::Download(dst)) },
        )
    }
}

// Constructed only for live, size-checked resources, never retained across a
// callback. The transaction reserves non-overlapping aligned staging slices.
enum CopyTarget {
    Buffer(*mut ffi::Buffer, u32),
    Image(*mut ffi::Texture, Rect),
}

impl CopyTarget {
    fn copy(
        self,
        cmd: *mut ffi::Command,
        staging: *mut ffi::Transfer,
        start: u32,
        bytes: u32,
        download: bool,
    ) -> Result<(), Error> {
        // SAFETY: both ranges validated before borrowing the command, SDL
        // closes the pass synchronously. No cycling or mapping during copy.
        let ok = unsafe {
            match self {
                Self::Buffer(b, offset) => {
                    ffi::pipit_buffer_copy(cmd, staging, start, b, offset, bytes, download)
                }
                Self::Image(t, rect) => {
                    ffi::pipit_image_copy(cmd, staging, start, t, rect, download)
                }
            }
        };
        success(ok, "encode GPU copy")
    }

    fn upload(self, tx: &mut Transaction<'_, Rc<Device>>, data: &[u8]) -> Result<(), Error> {
        let bytes = data.len() as u32;
        tx.upload(bytes, |cmd, set, start| {
            let upload = set.upload()?;
            // SAFETY: exact validated length and exclusive staging reservation.
            unsafe { upload.transfer(start, Mapping::Upload(data))? };
            self.copy(cmd.0.as_ptr(), upload.raw(), start, bytes, false)
        })
    }
}

pub(super) struct Copy(std::ptr::NonNull<ffi::CopyPass>);
impl Drop for Copy {
    fn drop(&mut self) {
        // SAFETY: the guard ends once, before cancellation or submission.
        unsafe { ffi::SDL_EndGPUCopyPass(self.0.as_ptr()) }
    }
}
impl<'id> Frame<'_, 'id> {
    pub(super) fn end_pass(&mut self) {
        self.active = None;
        self.copy = None;
    }

    /// Tightly packed whole image, including complete compressed edge blocks.
    pub fn write_texture(&mut self, id: GpuTextureId, data: &[u8]) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| {
            let image = self.resources.textures.get(id.key())?;
            if image.desc.transfer_bytes()? as usize != data.len() {
                return Err(Error::Graphics("incorrect texture byte count"));
            }
            CopyTarget::Image(image.handle.raw(), Rect::full(image.desc.size)).upload(tx, data)?;
            finish_image(tx, image)
        })
    }

    pub fn write_buffer(&mut self, id: GpuBufferId, offset: u32, data: &[u8]) -> Result<(), Error> {
        self.active = None;
        self.tx.step(|tx| {
            let buffer = self.resources.buffer(id.range())?;
            let highest = buffer.stream.upload(offset, data)?;
            let bytes = data.len() as u32;
            tx.upload(bytes, |cmd, set, start| {
                let upload = set.upload()?;
                // SAFETY: bounded non-overlapping staging slices, unmapped before
                // use. All commands are on this transaction and in issue order.
                unsafe {
                    upload.transfer(start, Mapping::Upload(data))?;
                    let pass = match &self.copy {
                        Some(pass) => pass.0,
                        None => {
                            let pass = crate::sdl::checked(
                                ffi::SDL_BeginGPUCopyPass(cmd.0.as_ptr()),
                                "begin upload pass",
                            )?;
                            self.copy = Some(Copy(pass));
                            pass
                        }
                    };
                    ffi::pipit_write_buffer(
                        pass.as_ptr(),
                        upload.raw(),
                        start,
                        buffer.handle.raw(),
                        offset,
                        bytes,
                    );
                }
                Ok(())
            })?;
            tx.journal().record(&buffer.stream.contents, highest);
            Ok(())
        })
    }

    /// Initialize the entire image before patching it.
    pub fn upload_texture(
        &mut self,
        image: &mut Texture2D<'id>,
        rect: Rect,
        data: &[u8],
    ) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| {
            image.image.upload(rect, data.len())?;
            CopyTarget::Image(image.handle.raw(), rect).upload(tx, data)?;
            tx.journal().write(&mut image.image.contents, 0);
            Ok(())
        })
    }

    /// Byte offsets. Index writes replace the entire stream.
    pub fn upload_buffer(
        &mut self,
        buffer: &mut Buffer<'id>,
        offset: u32,
        data: &[u8],
    ) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| upload_stream(tx, buffer, offset, data))
    }
}

fn finish_image(
    tx: &mut Transaction<'_, Rc<Device>>,
    image: &super::table::Surface,
) -> Result<(), Error> {
    if image.desc.usage == super::TextureUsage::Mipmapped {
        // SAFETY: copy pass is closed, the descriptor guarantees >1 levels,
        // and both partial and complete updates have initialized level zero.
        unsafe {
            ffi::SDL_GenerateMipmapsForGPUTexture(tx.command()?.0.as_ptr(), image.handle.raw())
        };
    }
    tx.journal().record(&image.contents, 0);
    Ok(())
}

fn upload_stream(
    tx: &mut Transaction<'_, Rc<Device>>,
    buffer: &Buffer<'_>,
    offset: u32,
    data: &[u8],
) -> Result<(), Error> {
    let highest = buffer.stream.upload(offset, data)?;
    CopyTarget::Buffer(buffer.handle.raw(), offset).upload(tx, data)?;
    tx.journal().record(&buffer.stream.contents, highest);
    Ok(())
}

use crate::graphics::{ReadbackId, TextureDesc, TextureFormat, state::Contents};
use std::cell::Cell;

pub(super) struct Download {
    staging: super::Owned<ffi::Transfer>,
    bytes: u32,
    serial: Cell<u64>,
    committed: Contents,
}

impl GraphicsDevice<'_> {
    /// Highest contiguous submitted serial whose fence has signalled.
    pub fn completed(&mut self, wait: bool) -> Result<u64, Error> {
        self.queue.poll(wait, |device, fence| {
            // SAFETY: live FIFO fence and its owning device, on the device thread.
            unsafe { ffi::SDL_QueryGPUFence(device.raw(), fence.raw()) }
        })
    }

    pub fn reserve_readback(&mut self, bytes: u32) -> Result<ReadbackId, Error> {
        if !(1..=1 << 30).contains(&bytes) {
            return Err(Error::InvalidLimits);
        }
        self.resources
            .downloads
            .insert(Download {
                staging: self.queue.backend.staging(bytes, true)?,
                bytes,
                serial: Cell::new(0),
                committed: Contents::default(),
            })
            .map(ReadbackId)
    }

    pub fn release_readback(&mut self, id: ReadbackId) -> Result<(), Error> {
        self.resources.downloads.release(id.0)
    }

    /// Nonblocking. Failed or rolled back transactions never expose staging data.
    pub fn map_readback(&mut self, id: ReadbackId, dst: &mut [u8]) -> Result<bool, Error> {
        let done = self.completed(false)?;
        let slot = self.resources.downloads.get_mut(id.0)?;
        slot.committed.value()?;
        if slot.bytes as usize != dst.len() {
            return Err(Error::Graphics("wrong download length"));
        }
        if slot.serial.get() > done {
            return Ok(false);
        }
        // SAFETY: exclusively borrowed, submitted exactly once, fence retired, exact byte count.
        unsafe { slot.staging.transfer(0, Mapping::Download(dst))? };
        self.queue.mapped();
        Ok(true)
    }

    pub fn supports_sampling(&self, format: TextureFormat) -> bool {
        #[cfg(not(test))]
        {
            unsafe extern "C" {
                fn pipit_sampleable(d: *mut ffi::Device, format: TextureFormat) -> bool;
            }
            // SAFETY: live device, repr(u32) selector checked by the bridge.
            unsafe { pipit_sampleable(self.queue.backend.raw(), format) }
        }
        #[cfg(test)]
        {
            format != TextureFormat::Depth32Float
        }
    }
}

fn region_bytes(desc: TextureDesc, rect: Rect) -> Result<u32, Error> {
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
        usage: if desc.usage == super::TextureUsage::Mipmapped {
            super::TextureUsage::Sampled
        } else {
            desc.usage
        },
        ..desc
    }
    .transfer_bytes()
}

impl Frame<'_, '_> {
    pub fn patch_texture(
        &mut self,
        id: GpuTextureId,
        rect: Rect,
        data: &[u8],
    ) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| {
            let image = self.resources.textures.get(id.key())?;
            if region_bytes(image.desc, rect)? as usize != data.len() {
                return Err(Error::Graphics("wrong patch length"));
            }
            if rect != Rect::full(image.desc.size) {
                image.contents.value()?;
            }
            CopyTarget::Image(image.handle.raw(), rect).upload(tx, data)?;
            finish_image(tx, image)
        })
    }

    pub fn download_region(
        &mut self,
        id: GpuTextureId,
        rect: Rect,
        dst: ReadbackId,
    ) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| {
            let image = self.resources.textures.get(id.key())?;
            image.contents.value()?;
            let bytes = region_bytes(image.desc, rect)?;
            let slot = self.resources.downloads.get(dst.0)?;
            CopyTarget::Image(image.handle.raw(), rect).download(tx, slot, bytes)
        })
    }

    pub fn download_buffer(&mut self, range: BufferRange, dst: ReadbackId) -> Result<(), Error> {
        self.end_pass();
        self.tx.step(|tx| {
            let buffer = self.resources.buffer(range)?;
            buffer.stream.contents.value()?;
            let slot = self.resources.downloads.get(dst.0)?;
            CopyTarget::Buffer(buffer.handle.raw(), range.offset).download(tx, slot, range.bytes)
        })
    }
}

impl CopyTarget {
    fn download(
        self,
        tx: &mut Transaction<'_, Rc<Device>>,
        slot: &Download,
        bytes: u32,
    ) -> Result<(), Error> {
        if slot.bytes != bytes || slot.committed.value().is_ok() {
            return Err(Error::Graphics("wrong or busy download slot"));
        }
        self.copy(tx.command()?.0.as_ptr(), slot.staging.raw(), 0, bytes, true)?;
        slot.serial.set(tx.record_download());
        tx.journal().record(&slot.committed, 0);
        Ok(())
    }
}
