//! No raw handles cross this module's safe host API. Each ring owns exactly
//! one context. Rc also pins all commands and teardown to the creating thread.
#[cfg(test)]
mod android_gpu;
mod ffi;
pub(crate) mod graphics;
use crate::graphics::queue::{Backend, Direction};

use crate::ring::{Driver, FrameRing, Limits};
use crate::sdl::{Subsystem, checked, success};
use crate::{Element, Error, FORMATS, Format, Kernel, Kind, Layout, Payload, Receipt, Stats};
use std::ffi::{CStr, CString};
use std::ptr::{self, NonNull};
use std::rc::Rc;

/// Single-threaded, windowless SDL3 GPU session with FIFO readback.
pub struct Offscreen {
    ring: FrameRing<Gpu>,
    driver: String,
    format: Format,
}

impl Offscreen {
    /// 1..=8 frames, each holding up to `capacity` float4s in whole groups.
    /// No transfer memory is allocated until the first nonempty submission.
    pub fn new(kernel: &Kernel<'_>, frames: usize, capacity: usize) -> Result<Self, Error> {
        let kernel = &kernel.0;
        let threads = kernel.layout().workgroup()[0];
        let limits = Limits::new(frames, capacity, threads as usize)?;
        let available = FORMATS
            .into_iter()
            .filter(|&format| kernel.select(&[format]).is_ok())
            .fold(0, |bits, format| bits | flag(format));
        let device = Device::open(available)?;
        let driver = device.driver()?;
        // SAFETY: the device is live. SDL flags are NOT PSHD discriminants.
        let supported = unsafe { ffi::SDL_GetGPUShaderFormats(device.raw()) };
        let payload = kernel.select(&formats(supported))?;
        let pipeline = device.pipeline(payload, kernel.layout())?;
        Ok(Self {
            ring: FrameRing::new(
                Gpu {
                    pipeline,
                    device: NativeBackend(device),
                },
                limits,
            ),
            driver,
            format: payload.format,
        })
    }

    pub fn driver(&self) -> &str {
        &self.driver
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn stats(&self) -> Stats {
        self.ring.stats()
    }

    /// Never blocks for a free slot. Empty slices do not acquire a command.
    /// The compute output belongs to an exclusive ring reservation.
    ///
    /// ```compile_fail,E0596
    /// use pipit_sdl::Offscreen;
    /// fn shared(gpu: &Offscreen) { let _ = gpu.submit(&[[0.; 4]; 8]); }
    /// ```
    pub fn submit(&mut self, input: &[Element]) -> Result<Receipt, Error> {
        self.ring.submit(input)
    }

    /// Returns None when empty or when the oldest frame is still in flight.
    pub fn try_read(&mut self) -> Result<Option<Vec<Element>>, Error> {
        self.ring.read(false)
    }

    /// Waits for the oldest submission, if any. Errors retain it for retry.
    pub fn wait_read(&mut self) -> Result<Option<Vec<Element>>, Error> {
        self.ring.read(true)
    }

    /// Resolve uncertain submission/cancellation by waiting for device idle.
    /// The uncertain result is discarded. Earlier readbacks remain queued.
    pub fn recover(&mut self) -> Result<(), Error> {
        self.ring.recover()
    }
}

fn flag(format: Format) -> u32 {
    match format {
        Format::SpirV => 1 << 1,
        Format::Dxil => 1 << 3,
        Format::Msl => 1 << 4,
        Format::Wgsl => 0,
    }
}

fn formats(mask: u32) -> Vec<Format> {
    FORMATS
        .into_iter()
        .filter(|&f| mask & flag(f) != 0)
        .collect()
}

struct Device {
    handle: NonNull<ffi::Device>,
    #[cfg(not(test))]
    _video: Subsystem,
}

impl Device {
    fn open(available: u32) -> Result<Rc<Self>, Error> {
        if available == 0 {
            return Err(Error::Shader("no compatible GPU shader format"));
        }
        let _video = Subsystem::video()?;
        // SAFETY: only formats actually shipped, no preferred driver or window.
        let raw = unsafe { ffi::pipit_gpu_device(available) };
        let device = Rc::new(Device {
            handle: checked(raw, "create GPU device")?,
            #[cfg(not(test))]
            _video,
        });
        Ok(device)
    }

    fn raw(&self) -> *mut ffi::Device {
        self.handle.as_ptr()
    }

    fn driver(&self) -> Result<String, Error> {
        // SAFETY: query a live device and copy its string while it is alive.
        let name = unsafe { ffi::SDL_GetGPUDeviceDriver(self.raw()) };
        let name = checked(name.cast_mut(), "query GPU driver")?;
        Ok(unsafe { CStr::from_ptr(name.as_ptr()) }
            .to_string_lossy()
            .into_owned())
    }

    fn pipeline(
        self: &Rc<Self>,
        payload: Payload<'_>,
        layout: &Layout,
    ) -> Result<Owned<ffi::Pipeline>, Error> {
        let counts = [
            Kind::Sampler,
            Kind::ReadTexture,
            Kind::ReadBuffer,
            Kind::WriteTexture,
            Kind::WriteBuffer,
            Kind::Uniform,
        ]
        .map(|kind| layout.count(kind));
        shader_code(payload, |code, entry| {
            // SAFETY: PSHD verified word lengths / MSL termination. Both code
            // and the exported (not necessarily logical) entry outlive creation.
            unsafe {
                self.own(
                    ffi::pipit_gpu_pipeline(
                        self.raw(),
                        flag(payload.format),
                        code,
                        payload.code.len(),
                        entry,
                        counts.as_ptr(),
                        layout.workgroup().as_ptr(),
                    ),
                    ffi::SDL_ReleaseGPUComputePipeline,
                    "create compute pipeline",
                )
            }
        })
    }

    fn staging(self: &Rc<Self>, bytes: u32, download: bool) -> Result<Owned<ffi::Transfer>, Error> {
        // SAFETY: one nonzero fixed-size transfer buffer on this device.
        unsafe {
            self.own(
                ffi::pipit_gpu_transfer(self.raw(), bytes, download),
                ffi::SDL_ReleaseGPUTransferBuffer,
                "create transfer buffer",
            )
        }
    }

    // SAFETY: handle must be newly owned by this device (or null) and paired
    // with its SDL release function. No Clone for the resulting ownership token.
    unsafe fn own<T>(
        self: &Rc<Self>,
        raw: *mut T,
        release: unsafe extern "C" fn(*mut ffi::Device, *mut T),
        operation: &'static str,
    ) -> Result<Owned<T>, Error> {
        Ok(Owned {
            device: self.clone(),
            handle: checked(raw, operation)?,
            release,
        })
    }
}

fn shader_code<T>(
    payload: Payload<'_>,
    build: impl FnOnce(*const u8, *const std::ffi::c_char) -> Result<T, Error>,
) -> Result<T, Error> {
    let entry = CString::new(payload.entry).map_err(|_| Error::Shader("invalid entry"))?;
    // A validated package may itself start at an unaligned address.
    let aligned: Vec<u32>;
    let code = if payload.format == Format::SpirV {
        aligned = payload
            .code
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_ne_bytes)
            .collect();
        aligned.as_ptr().cast()
    } else {
        payload.code.as_ptr()
    };
    build(code, entry.as_ptr())
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: last strong reference; all children have been released.
        unsafe { ffi::SDL_DestroyGPUDevice(self.raw()) }
    }
}

struct Owned<T> {
    device: Rc<Device>,
    handle: NonNull<T>,
    release: unsafe extern "C" fn(*mut ffi::Device, *mut T),
}

impl<T> Owned<T> {
    fn raw(&self) -> *mut T {
        self.handle.as_ptr()
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: unique handle, matched release and retained parent by own().
        unsafe { (self.release)(self.device.raw(), self.raw()) }
    }
}

struct Gpu {
    pipeline: Owned<ffi::Pipeline>,
    device: NativeBackend,
}

struct Buffers {
    input: Owned<ffi::Buffer>,
    output: Owned<ffi::Buffer>,
    upload: Owned<ffi::Transfer>,
    download: Owned<ffi::Transfer>,
    bytes: u32,
}

struct Command(NonNull<ffi::Command>);

enum Mapping<'a, T> {
    Upload(&'a [T]),
    Download(&'a mut [T]),
}

impl Owned<ffi::Transfer> {
    // SAFETY: T must have no padding and accept every bit pattern. Caller
    // guarantees the range is within this unmapped buffer, disjoint from
    // pending uploads or a download whose fence has already been waited on.
    unsafe fn transfer<T>(&mut self, start: u32, data: Mapping<'_, T>) -> Result<(), Error> {
        let device = self.device.raw();
        // SAFETY: copy as bytes (no GPU alignment assumption). No fallible
        // operations between obtaining the mapping and unmapping it.
        unsafe {
            let raw = ffi::SDL_MapGPUTransferBuffer(device, self.raw(), false);
            let mapped = checked(raw, "map transfer buffer")?
                .cast::<u8>()
                .as_ptr()
                .add(start as usize);
            match data {
                Mapping::Upload(src) => {
                    ptr::copy_nonoverlapping(src.as_ptr().cast(), mapped, size_of_val(src))
                }
                Mapping::Download(dst) => {
                    ptr::copy_nonoverlapping(mapped, dst.as_mut_ptr().cast(), size_of_val(dst))
                }
            }
            ffi::SDL_UnmapGPUTransferBuffer(device, self.raw());
        }
        Ok(())
    }
}

impl Buffers {
    fn transfer(&mut self, data: Mapping<'_, Element>) -> Result<(), Error> {
        let (buffer, len) = match &data {
            Mapping::Upload(input) => (&mut self.upload, size_of_val(*input)),
            Mapping::Download(output) => (&mut self.download, size_of_val(&**output)),
        };
        if len > self.bytes as usize {
            return Err(Error::InvalidDispatch);
        }
        // SAFETY: float4 has no padding; exclusive ring set and checked prefix.
        unsafe { buffer.transfer(0, data) }
    }
}

impl Driver for Gpu {
    type Buffers = Buffers;
    type Command = Command;
    type Fence = Owned<ffi::Fence>;

    fn allocate(&self, bytes: u32) -> Result<Buffers, Error> {
        let d = &self.device;
        // SAFETY: one device, bounded nonzero sizes. Each successful creation
        // is immediately owned, so partial construction releases its prefix.
        let storage = |write| unsafe {
            d.own(
                ffi::pipit_gpu_buffer(d.raw(), bytes, write),
                ffi::SDL_ReleaseGPUBuffer,
                "create storage buffer",
            )
        };
        Ok(Buffers {
            input: storage(false)?,
            output: storage(true)?,
            upload: d.staging(bytes, false)?,
            download: d.staging(bytes, true)?,
            bytes,
        })
    }

    fn upload(&self, buffers: &mut Buffers, input: &[Element]) -> Result<(), Error> {
        buffers.transfer(Mapping::Upload(input))
    }

    fn acquire(&self) -> Result<Command, Error> {
        self.device.command()
    }
    fn encode(
        &self,
        cmd: &mut Command,
        b: &mut Buffers,
        bytes: u32,
        groups: u32,
    ) -> Result<(), Error> {
        // SAFETY: the ring retains this unmapped set, command and pipeline.
        // Whole workgroups cover exactly the validated prefix of each buffer.
        let ok = unsafe {
            ffi::pipit_gpu_encode(
                cmd.0.as_ptr(),
                self.pipeline.raw(),
                b.input.raw(),
                b.output.raw(),
                b.upload.raw(),
                b.download.raw(),
                bytes,
                groups,
            )
        };
        success(ok, "encode offscreen passes")
    }

    fn cancel(&self, cmd: Command) -> bool {
        self.device.cancel(cmd)
    }
    fn submit(&self, cmd: Command) -> Result<Self::Fence, Error> {
        self.device.submit(cmd)
    }
    fn ready(&self, fence: &Self::Fence) -> bool {
        // SAFETY: query while the submission owns its fence.
        unsafe { ffi::SDL_QueryGPUFence(self.device.raw(), fence.raw()) }
    }

    fn wait(&self, fence: &Self::Fence) -> Result<(), Error> {
        self.device.wait(fence)
    }
    fn read(&self, buffers: &mut Buffers, output: &mut [Element]) -> Result<(), Error> {
        buffers.transfer(Mapping::Download(output))
    }

    fn idle(&self) -> Result<(), Error> {
        self.device.idle()
    }
}

// The first transfer buys only its direction. Reusing a fenced baseline
// set for the opposite direction can lazily add the other buffer.
struct Transfers {
    device: Rc<Device>,
    capacity: u32,
    upload: Option<Owned<ffi::Transfer>>,
    download: Option<Owned<ffi::Transfer>>,
}

impl Transfers {
    fn upload(&mut self) -> Result<&mut Owned<ffi::Transfer>, Error> {
        Ok(match &mut self.upload {
            Some(buffer) => buffer,
            slot @ None => slot.insert(self.device.staging(self.capacity, false)?),
        })
    }

    fn download(&mut self) -> Result<&mut Owned<ffi::Transfer>, Error> {
        Ok(match &mut self.download {
            Some(buffer) => buffer,
            slot @ None => slot.insert(self.device.staging(self.capacity, true)?),
        })
    }
}

// Local adapter: resource ownership remains shared with the original SDL device.
struct NativeBackend(Rc<Device>);

impl std::ops::Deref for NativeBackend {
    type Target = Rc<Device>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Backend for NativeBackend {
    type Command = Command;
    type Fence = Owned<ffi::Fence>;
    type Set = Transfers;

    fn allocate(&self, bytes: u32, direction: Direction) -> Result<Self::Set, Error> {
        let mut set = Transfers {
            device: Rc::clone(self),
            capacity: bytes,
            upload: None,
            download: None,
        };
        match direction {
            Direction::Upload => set.upload()?,
            Direction::Download => set.download()?,
        };
        Ok(set)
    }
    fn command(&self) -> Result<Command, Error> {
        // SAFETY: Recording takes unique ownership on this thread.
        let raw = unsafe { ffi::SDL_AcquireGPUCommandBuffer(self.raw()) };
        checked(raw, "acquire command").map(Command)
    }

    fn cancel(&self, cmd: Command) -> bool {
        // SAFETY: no live pass or swapchain; consumes once on this thread.
        unsafe { ffi::SDL_CancelGPUCommandBuffer(cmd.0.as_ptr()) }
    }

    fn submit(&self, cmd: Command) -> Result<Self::Fence, Error> {
        // SAFETY: closed passes, consuming command on its acquisition thread.
        unsafe {
            self.own(
                ffi::SDL_SubmitGPUCommandBufferAndAcquireFence(cmd.0.as_ptr()),
                ffi::SDL_ReleaseGPUFence,
                "submit and acquire fence",
            )
        }
    }

    fn wait(&self, fence: &Self::Fence) -> Result<(), Error> {
        // SAFETY: one live fence pointer, borrowed until the wait returns.
        let ok = unsafe { ffi::SDL_WaitForGPUFences(self.raw(), true, &fence.raw(), 1) };
        success(ok, "wait for fence")
    }

    fn idle(&self) -> Result<(), Error> {
        // SAFETY: the ring retains its device and outstanding resources.
        success(
            unsafe { ffi::SDL_WaitForGPUIdle(self.raw()) },
            "wait for GPU idle",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdl_flags_ignore_private_dxbc_and_metallib() {
        assert!(formats(0b10_0101).is_empty());
        assert_eq!(flag(Format::Wgsl), 0);
        assert!(!FORMATS.contains(&Format::Wgsl));
        assert_eq!(formats(2), [Format::SpirV]);
        assert_eq!(formats(8), [Format::Dxil]);
        assert_eq!(formats(16), [Format::Msl]);
        assert_eq!(formats(u32::MAX), FORMATS);
    }
}
