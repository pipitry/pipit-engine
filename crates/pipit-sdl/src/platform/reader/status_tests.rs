//! Inject SDL statuses upstream of the C bridge, without relying on OS timing.
use super::*;

// SDL_iostream.h (SDL 3.4.22), desktop ABI only.
const ERROR: c_int = 1;
const NOT_READY: c_int = 3;
const LENGTH: u64 = 8;

#[repr(C)]
struct Interface {
    version: u32,
    size: Option<extern "C" fn(*mut c_void) -> i64>,
    seek: extern "C" fn(*mut c_void, i64, c_int) -> i64,
    read: unsafe extern "C" fn(*mut c_void, *mut u8, usize, *mut c_int) -> usize,
    write: Option<extern "C" fn(*mut c_void, *const u8, usize, *mut c_int) -> usize>,
    flush: Option<extern "C" fn(*mut c_void, *mut c_int) -> bool>,
    close: Option<extern "C" fn(*mut c_void) -> bool>,
}

unsafe extern "C" {
    fn SDL_OpenIO(interface: *const Interface, userdata: *mut c_void) -> *mut c_void;
}

extern "C" fn seek(_: *mut c_void, offset: i64, origin: c_int) -> i64 {
    if origin == 0 { offset } else { -1 }
}

unsafe extern "C" fn read<const STATUS: c_int, const PARTIAL: bool>(
    _: *mut c_void,
    dst: *mut u8,
    size: usize,
    status: *mut c_int,
) -> usize {
    // SAFETY: SDL supplies a writable status and size bytes of output.
    unsafe { *status = STATUS };
    if PARTIAL && size > 0 {
        unsafe { *dst = 42 };
        1
    } else {
        0
    }
}

fn stream<const STATUS: c_int, const PARTIAL: bool>() -> io::Result<IoReader> {
    let interface = Interface {
        version: size_of::<Interface>() as u32,
        size: None,
        seek,
        read: read::<STATUS, PARTIAL>,
        write: None,
        flush: None,
        close: None,
    };
    // SAFETY: SDL copies the interface. Neither callback needs user data.
    let raw = unsafe { SDL_OpenIO(&interface, std::ptr::null_mut()) };
    Ok(IoReader {
        stream: NonNull::new(raw).ok_or_else(|| Error::other(failure("SDL_OpenIO")))?,
        length: LENGTH,
        position: 0,
        pending_error: None,
    })
}

#[test]
fn not_ready_without_bytes_would_block() -> io::Result<()> {
    let mut reader = stream::<NOT_READY, false>()?;
    assert_eq!(
        reader.read(&mut [0]).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    assert_eq!(reader.stream_position()?, 0);
    Ok(())
}

fn partial_read<const STATUS: c_int>(kind: ErrorKind, from: SeekFrom, pos: u64) -> io::Result<()> {
    let mut reader = stream::<STATUS, true>()?;
    let mut buf = [0; 4];
    assert_eq!(reader.read(&mut buf)?, 1);
    assert_eq!(buf[0], 42);
    assert_eq!(reader.stream_position()?, 1);
    assert_eq!(reader.seek(from)?, pos);
    assert_eq!(reader.read(&mut [])?, 0);
    assert_eq!(reader.read(&mut buf).unwrap_err().kind(), kind);
    assert_eq!(reader.stream_position()?, pos);
    assert_eq!(reader.read(&mut buf)?, usize::from(pos <= reader.len()));
    Ok(())
}

#[test]
fn partial_not_ready_defers_would_block() -> io::Result<()> {
    partial_read::<NOT_READY>(ErrorKind::WouldBlock, SeekFrom::Current(0), 1)
}

#[test]
fn deferred_errors_survive_seek() -> io::Result<()> {
    partial_read::<ERROR>(ErrorKind::Other, SeekFrom::Start(3), 3)?;
    partial_read::<NOT_READY>(ErrorKind::WouldBlock, SeekFrom::Start(3), 3)
}

#[test]
fn deferred_errors_precede_logical_eof() -> io::Result<()> {
    let past_end = LENGTH + 10;
    partial_read::<ERROR>(ErrorKind::Other, SeekFrom::Start(past_end), past_end)?;
    partial_read::<NOT_READY>(ErrorKind::WouldBlock, SeekFrom::Start(past_end), past_end)
}
