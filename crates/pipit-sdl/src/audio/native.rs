//! SDL 3.4.22 push stream. No callback, device or raw pointer escapes.
use super::{Frame, Pump, Queue, RATE};
use crate::Error;
use crate::sdl::{Subsystem, checked, failure, success};
use std::ffi::{CStr, c_char, c_void};
use std::ptr::NonNull;

unsafe extern "C" {
    fn pipit_open_audio(rate: i32) -> *mut c_void;
    fn SDL_GetCurrentAudioDriver() -> *const c_char;
    fn SDL_GetAudioStreamQueued(stream: *mut c_void) -> i32;
    fn SDL_PutAudioStreamData(stream: *mut c_void, data: *const c_void, len: i32) -> bool;
    fn SDL_FlushAudioStream(stream: *mut c_void) -> bool;
    fn SDL_ClearAudioStream(stream: *mut c_void) -> bool;
    fn SDL_PauseAudioStreamDevice(stream: *mut c_void) -> bool;
    fn SDL_ResumeAudioStreamDevice(stream: *mut c_void) -> bool;
    fn SDL_AudioStreamDevicePaused(stream: *mut c_void) -> bool;
    fn SDL_DestroyAudioStream(stream: *mut c_void);
}

/// Main-thread playback endpoint for [`Pump`] or a host-owned queue driver.
pub struct Stream {
    raw: NonNull<c_void>,
    _audio: Subsystem,
}

impl Stream {
    /// Open the default playback device paused on the SDL main thread.
    /// Move the stream into one exclusive writer; queue depths use input frames.
    pub fn open() -> Result<Self, Error> {
        let audio = Subsystem::audio()?;
        // SAFETY: SDL copies the C spec; playback begins paused.
        let raw = checked(unsafe { pipit_open_audio(RATE) }, "open playback stream")?;
        Ok(Self { raw, _audio: audio })
    }
}

impl Pump<Stream> {
    /// Open default playback on the SDL main thread.
    pub fn open() -> Result<Self, Error> {
        Stream::open().map(Self::new)
    }

    /// Replace a lost or reconfigured device. Stay in Discard even on failure.
    pub fn reopen(&mut self) -> Result<(), Error> {
        // The old device may already be lost. Best-effort quiescing must
        // not prevent replacement when it can no longer answer calls.
        let _ = self.discard();
        self.queue = Stream::open()?;
        Ok(())
    }

    pub fn driver(&self) -> Result<&str, Error> {
        // SAFETY: SDL owns this static name while our audio ref is live.
        let name = checked(
            unsafe { SDL_GetCurrentAudioDriver() }.cast_mut(),
            "audio driver",
        )?;
        Ok(unsafe { CStr::from_ptr(name.as_ptr()) }
            .to_str()
            .unwrap_or("unknown"))
    }

    pub fn paused(&self) -> bool {
        // SAFETY: this stream retains its associated device until drop.
        unsafe { SDL_AudioStreamDevicePaused(self.queue.raw.as_ptr()) }
    }

    pub fn queued_frames(&self) -> Result<usize, Error> {
        self.queue.queued()
    }
}

impl Queue for Stream {
    fn queued(&self) -> Result<usize, Error> {
        // SAFETY: the input spec never changes, so input bytes count whole frames.
        let bytes = unsafe { SDL_GetAudioStreamQueued(self.raw.as_ptr()) };
        if bytes < 0 {
            return Err(failure("query audio queue"));
        }
        if !(bytes as usize).is_multiple_of(size_of::<Frame>()) {
            return Err(Error::Driver {
                operation: "audio queue",
                detail: "partial frame".into(),
            });
        }
        Ok(bytes as usize / size_of::<Frame>())
    }

    fn put(&mut self, frames: &[Frame]) -> Result<(), Error> {
        let bytes = i32::try_from(size_of_val(frames)).map_err(|_| Error::Driver {
            operation: "queue audio",
            detail: "block too large".into(),
        })?;
        // SAFETY: contiguous native-endian stereo f32; SDL copies before returning.
        let ok =
            unsafe { SDL_PutAudioStreamData(self.raw.as_ptr(), frames.as_ptr().cast(), bytes) };
        success(ok, "queue audio")
    }

    fn flush(&mut self) -> Result<(), Error> {
        // SAFETY: unique live playback stream, flush resampler tail before drain.
        success(
            unsafe { SDL_FlushAudioStream(self.raw.as_ptr()) },
            "flush audio",
        )
    }

    fn pause(&mut self) -> Result<(), Error> {
        // SAFETY: this stream owns its associated device.
        success(
            unsafe { SDL_PauseAudioStreamDevice(self.raw.as_ptr()) },
            "pause audio",
        )
    }

    fn resume(&mut self) -> Result<(), Error> {
        // SAFETY: this stream owns its associated device.
        success(
            unsafe { SDL_ResumeAudioStreamDevice(self.raw.as_ptr()) },
            "resume audio",
        )
    }

    fn clear(&mut self) -> Result<(), Error> {
        // SAFETY: exclusive stream, called only after a successful pause.
        success(
            unsafe { SDL_ClearAudioStream(self.raw.as_ptr()) },
            "clear audio",
        )
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: sole owner. This also closes the logical device; do not close twice.
        unsafe { SDL_DestroyAudioStream(self.raw.as_ptr()) }
    }
}
