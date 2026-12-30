use super::validate_relative_path;
use crate::sdl::failure;
use std::{
    ffi::{CString, c_char, c_int, c_void},
    io::{self, Error, ErrorKind, Read, Seek, SeekFrom},
    path::{Component, Path},
    ptr::NonNull,
};

// Private bridge code from pipit_io_read, not SDL_IOStatus's discriminant.
const BRIDGE_NOT_READY: c_int = -2;

unsafe extern "C" {
    fn pipit_io_open(path: *const c_char) -> *mut c_void;
    fn pipit_io_size(stream: *mut c_void) -> i64;
    fn pipit_io_seek(stream: *mut c_void, offset: i64, origin: c_int) -> i64;
    fn pipit_io_read(stream: *mut c_void, dst: *mut u8, size: usize, count: *mut usize) -> c_int;
    fn pipit_io_close(stream: *mut c_void);
}

/// One exclusively owned, read-only SDL stream. The file must remain unchanged
/// while open. The length is queried at open; data is read on demand.
///
/// Ownership can move between threads (`Send`), but a stream cannot be shared
/// (`!Sync`). Open a new reader for each concurrent cursor.
///
/// ```compile_fail
/// fn shared<T: Sync>() {}
/// shared::<pipit_sdl::platform::IoReader>();
/// ```
#[derive(Debug)]
pub struct IoReader {
    stream: NonNull<c_void>,
    length: u64,
    position: u64,
    pending_error: Option<Error>,
}

// SAFETY: SDL_IOFromFile may run on any thread. SDL permits using and closing
// the stream on different threads, just not simultaneously. The handle never
// escapes and all native operations after open require exclusive access.
unsafe impl Send for IoReader {}

impl Drop for IoReader {
    fn drop(&mut self) {
        // SAFETY: this is the only owner, including on a failed size query.
        unsafe { pipit_io_close(self.stream.as_ptr()) }
    }
}

/// Open a validated relative key with SDL. On Android, SDL 3.4.22 checks private
/// storage first, then falls back to APK assets via AAssetManager. Use after
/// SDLActivity initialization. On desktop the base is the working directory.
/// As with [`validate_relative_path`], this is not a symlink sandbox.
pub fn open_asset(path: impl AsRef<Path>) -> io::Result<IoReader> {
    let path = utf8(path.as_ref())?;
    validate_relative_path(path)?;
    open(path)
}

/// Open a trusted absolute file name or a relative key as in [`open_asset`].
/// Paths must be UTF-8, nonempty, and free of NULs and parent components.
/// Use [`open_asset`] instead for inputs that must not select absolute files.
pub fn open_read(path: impl AsRef<Path>) -> io::Result<IoReader> {
    let path = path.as_ref();
    if !path.is_absolute() {
        return open_asset(path);
    }
    if path.components().any(|p| p == Component::ParentDir) {
        return Err(ErrorKind::InvalidInput.into());
    }
    open(utf8(path)?)
}

fn utf8(path: &Path) -> io::Result<&str> {
    path.to_str().ok_or_else(|| ErrorKind::InvalidInput.into())
}

fn open_error(path: &str) -> Error {
    let error = failure("SDL_IOFromFile");
    // SDL only exposes text, not errno. Its Android backend reports a missing
    // AAsset separately from asset-manager initialization failures.
    #[cfg(target_os = "android")]
    if !Path::new(path).is_absolute() {
        let missing = matches!(&error, crate::Error::Driver { detail, .. }
            if detail.starts_with("Couldn't open asset '"));
        return if missing {
            Error::new(ErrorKind::NotFound, error)
        } else {
            Error::other(error)
        };
    }
    let kind = std::fs::metadata(path)
        .err()
        .map_or(ErrorKind::Other, |e| e.kind());
    Error::new(kind, error)
}

fn open(path: &str) -> io::Result<IoReader> {
    let name = CString::new(path).map_err(|e| Error::new(ErrorKind::InvalidInput, e))?;
    #[cfg(target_os = "android")]
    let _guard = super::ANDROID_OPEN
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // SAFETY: name is live and NUL-terminated. SDL transfers a new stream or null.
    let raw = unsafe { pipit_io_open(name.as_ptr()) };
    let mut reader = IoReader {
        stream: NonNull::new(raw).ok_or_else(|| open_error(path))?,
        length: 0,
        position: 0,
        pending_error: None,
    };
    // SAFETY: the live, exclusively owned stream is closed by reader on error.
    reader.length = u64::try_from(unsafe { pipit_io_size(raw) })
        .map_err(|_| Error::other(failure("SDL_GetIOSize")))?;
    Ok(reader)
}

impl IoReader {
    /// File length in bytes at open, independent of cursor position.
    pub fn len(&self) -> u64 {
        self.length
    }

    /// Whether the file contained no bytes at open.
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }
}

impl Read for IoReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Some(error) = self.pending_error.take() {
            return Err(error);
        }
        if self.position > self.length {
            return Ok(0);
        }
        let mut filled = 0;
        while filled < buf.len() {
            // Android AAsset_read returns int, and Windows ReadFile takes DWORD.
            let dst = &mut buf[filled..];
            let size = dst.len().min(i32::MAX as usize);
            let mut count = 0;
            // SAFETY: exclusive live stream; dst holds size writable bytes and
            // the bridge initializes count without retaining either pointer.
            let status =
                unsafe { pipit_io_read(self.stream.as_ptr(), dst.as_mut_ptr(), size, &mut count) };
            filled += count;
            self.position += count as u64;
            if status < 0 {
                let error = if status == BRIDGE_NOT_READY {
                    Error::new(ErrorKind::WouldBlock, "SDL_ReadIO: stream not ready")
                } else {
                    Error::other(failure("SDL_ReadIO"))
                };
                if filled == 0 {
                    return Err(error);
                }
                // Read cannot return bytes and an error together. Preserve both.
                self.pending_error = Some(error);
                break;
            }
            if status == 0 {
                break;
            }
        }
        Ok(filled)
    }
}

impl Seek for IoReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let (base, delta, origin) = match from {
            SeekFrom::Start(pos) => (
                0,
                i64::try_from(pos).map_err(|_| ErrorKind::InvalidInput)?,
                0,
            ),
            SeekFrom::Current(0) => return Ok(self.position),
            SeekFrom::Current(delta) => (self.position, delta, 1),
            SeekFrom::End(delta) => (self.length, delta, 2),
        };
        // Check both bounds before touching SDL, including its read-ahead buffer.
        let target = base
            .checked_add_signed(delta)
            .filter(|&pos| pos <= i64::MAX as u64)
            .ok_or(ErrorKind::InvalidInput)?;
        // AAsset_seek64 need not accept a position past EOF. Represent that
        // position logically; re-enter the file with an absolute seek.
        if target <= self.length {
            let (delta, origin) = if self.position > self.length {
                (target as i64, 0)
            } else {
                (delta, origin)
            };
            // SAFETY: exclusive stream, validated signed offset and bridge origin.
            let pos = unsafe { pipit_io_seek(self.stream.as_ptr(), delta, origin) };
            self.position = u64::try_from(pos).map_err(|_| Error::other(failure("SDL_SeekIO")))?;
        } else {
            self.position = target;
        }
        Ok(self.position)
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux", windows)))]
mod status_tests;

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
#[test]
fn read_failure_is_not_eof() -> io::Result<()> {
    unsafe extern "C" {
        fn SDL_IOFromFile(path: *const c_char, mode: *const c_char) -> *mut c_void;
    }
    // SAFETY: deliberately inject a write-only stream to provoke stdio ferror
    // on read. No bytes are written. Ownership transfers to the reader as usual.
    let raw = unsafe { SDL_IOFromFile(c"/dev/null".as_ptr(), c"wb".as_ptr()) };
    let mut reader = IoReader {
        stream: NonNull::new(raw).ok_or_else(|| Error::other(failure("open test stream")))?,
        length: 0,
        position: 0,
        pending_error: None,
    };
    let error = reader.read(&mut [0]).unwrap_err();
    assert!(error.to_string().contains("SDL_ReadIO"));
    Ok(())
}
