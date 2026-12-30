use crate::text::atlas::pixel_count;
use crate::text::{Bitmap, Error, GlyphAtlas, Metrics, Upload};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

unsafe extern "C" {
    fn pipit_ttf_init() -> bool;
    fn pipit_ttf_quit();
    fn pipit_ttf_cleanup_thread();
    fn pipit_ttf_version() -> c_int;
    #[cfg(test)]
    fn pipit_ttf_count() -> c_int;
    fn pipit_ttf_error() -> *const c_char;
    fn pipit_ttf_open(
        data: *const c_void,
        len: usize,
        size: f32,
        stream: *mut *mut c_void,
    ) -> *mut c_void;
    fn pipit_ttf_close(font: *mut c_void, stream: *mut c_void);
    fn pipit_ttf_measure(
        font: *mut c_void,
        text: *const c_char,
        len: usize,
        wrap: c_int,
        w: *mut c_int,
        h: *mut c_int,
        baseline: *mut c_int,
    ) -> bool;
    fn pipit_ttf_has(font: *mut c_void, ch: u32) -> bool;
    fn pipit_ttf_kerning(font: *mut c_void, left: u32, right: u32) -> c_int;
    fn pipit_ttf_resize(
        font: *mut c_void,
        size: f32,
        height: *mut c_int,
        ascent: *mut c_int,
    ) -> bool;
    fn pipit_ttf_advance(font: *mut c_void, ch: u32, advance: *mut c_int) -> bool;
    fn pipit_ttf_render(
        font: *mut c_void,
        ch: u32,
        w: *mut c_int,
        h: *mut c_int,
        bearing: *mut c_int,
    ) -> *mut c_void;
    fn pipit_ttf_copy(surface: *mut c_void, out: *mut u8, capacity: usize) -> bool;
    fn pipit_ttf_destroy(surface: *mut c_void);
}

// SDL3_ttf 3.2.2 shares one FT_Library. It locks FT_Open_Face but not
// FT_Done_Face, even for distinct thread-affine fonts. Serialize operations,
// not host lifetimes: several hosts can coexist on the same thread.
type TtfGuard = MutexGuard<'static, ()>;

fn lock_ttf() -> TtfGuard {
    static TTF: Mutex<()> = Mutex::new(());
    TTF.lock().unwrap_or_else(|e| e.into_inner())
}

fn native_error(_guard: &TtfGuard) -> Error {
    // SAFETY: SDL_GetError returns a non-null, thread-local C string. Copy it
    // before any other SDL operation can change the message.
    let message = unsafe { CStr::from_ptr(pipit_ttf_error()) };
    Error::Native(message.to_string_lossy().into_owned())
}

fn dimension(n: c_int) -> Result<u32, Error> {
    n.try_into().map_err(|_| Error::InvalidSize)
}

// SDL does not reclaim its error buffer on threads it did not create.
// Cleanup is thread-wide, not host-local: defer it until thread teardown.
struct ThreadExit;

thread_local! {
    static THREAD_EXIT: ThreadExit = const { ThreadExit };
}

impl Drop for ThreadExit {
    fn drop(&mut self) {
        // SAFETY: SDL_CleanupTLS only touches this thread's SDL storage, not
        // SDL_ttf. It can invoke other libraries' TLS destructors, so do not
        // hold the non-reentrant TTF lock across their callbacks.
        unsafe { pipit_ttf_cleanup_thread() };
    }
}

/// One balanced SDL3_ttf initialization. A host and its fonts stay on the
/// creating thread. No raw handles or independent shutdown operation escape.
///
/// ```compile_fail,E0505
/// use pipit_ui::text::TtfHost;
/// let host = TtfHost::new().unwrap();
/// let font = host.open_font(vec![0], 16.0).unwrap();
/// drop(host);
/// drop(font);
/// ```
///
/// ```compile_fail,E0515
/// use pipit_ui::text::{Font, TtfHost};
/// fn escape(bytes: Vec<u8>) -> Font<'static> {
///     let host = TtfHost::new().unwrap();
///     host.open_font(bytes, 16.0).unwrap()
/// }
/// ```
pub struct TtfHost {
    _thread: PhantomData<Rc<()>>,
}

impl TtfHost {
    pub fn new() -> Result<Self, Error> {
        THREAD_EXIT
            .try_with(|_| ())
            .map_err(|_| Error::Native("thread is exiting".into()))?;
        let guard = lock_ttf();
        // SAFETY: serialized with all init/quit calls in this crate. Only
        // success creates a host, whose Drop consumes the matching reference.
        if !unsafe { pipit_ttf_init() } {
            return Err(native_error(&guard));
        }
        Ok(Self {
            _thread: PhantomData,
        })
    }

    /// Linked version in SDL numeric format, e.g. 3_002_002 for 3.2.2.
    pub fn version(&self) -> i32 {
        let _guard = lock_ttf();
        // SAFETY: self witnesses successful initialization.
        unsafe { pipit_ttf_version() }
    }

    /// Take ownership of the backing store; the stream may read lazily.
    pub fn open_font(&self, bytes: Vec<u8>, points: f32) -> Result<Font<'_>, Error> {
        self.open_shared(Rc::new(bytes), points)
    }

    fn open_shared(&self, bytes: Rc<Vec<u8>>, points: f32) -> Result<Font<'_>, Error> {
        if bytes.is_empty() || !(0.0 < points && points <= 4096.0) {
            return Err(Error::InvalidSize);
        }
        let mut stream = ptr::null_mut();
        let guard = lock_ttf();
        // SAFETY: bytes is moved, never resized or exposed; on failure the
        // bridge closes its stream. On success Font owns both native handles.
        let raw =
            unsafe { pipit_ttf_open(bytes.as_ptr().cast(), bytes.len(), points, &mut stream) };
        Ok(Font {
            raw: NonNull::new(raw).ok_or_else(|| native_error(&guard))?,
            stream,
            host: self,
            bytes,
            scratch: Vec::new(),
        })
    }
}

impl Drop for TtfHost {
    fn drop(&mut self) {
        let _guard = lock_ttf();
        // SAFETY: all usable Font handles borrowing this host are gone.
        unsafe { pipit_ttf_quit() };
    }
}

/// A fixed face and point size, borrowing its host for the entire lifetime.
pub struct Font<'host> {
    raw: NonNull<c_void>,
    stream: *mut c_void,
    host: &'host TtfHost,
    bytes: Rc<Vec<u8>>,
    scratch: Vec<u8>,
}

impl Drop for Font<'_> {
    fn drop(&mut self) {
        let _guard = lock_ttf();
        // SAFETY: unique handles, host and backing bytes still live. Close
        // the font first, then the stream, before Rust drops the byte vector.
        unsafe { pipit_ttf_close(self.raw.as_ptr(), self.stream) };
    }
}

// Keep the render lock through copy and destruction, including early returns.
struct Surface {
    raw: NonNull<c_void>,
    guard: TtfGuard,
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: both render paths return a newly owned surface.
        unsafe { pipit_ttf_destroy(self.raw.as_ptr()) };
    }
}

impl<'host> Font<'host> {
    // A separate stream keeps on-demand size changes away from layout's
    // advance and kerning caches. Only the immutable backing allocation is shared.
    pub(super) fn raster_face(&self, points: f32) -> Result<Self, Error> {
        self.host.open_shared(self.bytes.clone(), points)
    }

    pub fn kerning(&self, left: char, right: char) -> i32 {
        let _guard = lock_ttf();
        // SAFETY: live font and two valid Unicode scalars on the owner thread.
        unsafe { pipit_ttf_kerning(self.raw.as_ptr(), left.into(), right.into()) }
    }

    pub(super) fn resize(&mut self, points: f32) -> Result<(i32, i32), Error> {
        if !(0. < points && points <= 4096.) {
            return Err(Error::InvalidSize);
        }
        let (mut height, mut ascent) = (0, 0);
        let guard = lock_ttf();
        // SAFETY: unique access on the owner thread and disjoint writable outputs.
        if !unsafe { pipit_ttf_resize(self.raw.as_ptr(), points, &mut height, &mut ascent) } {
            return Err(native_error(&guard));
        }
        Ok((height, ascent))
    }

    /// Native UTF-8 measurement, wrapping on line endings and (when nonzero)
    /// at the given pixel width. Unlike `layout`, this uses native shaping.
    pub fn measure(&self, text: &str, wrap_width: u32) -> Result<Metrics, Error> {
        if text.is_empty() {
            return Ok(Metrics::default());
        }
        let wrap = wrap_width.try_into().map_err(|_| Error::InvalidSize)?;
        let (mut w, mut h, mut baseline) = (0, 0, 0);
        let guard = lock_ttf();
        // SAFETY: text is valid UTF-8 with an explicit nonzero byte length;
        // the font is live and the three outputs are independent.
        let ok = unsafe {
            pipit_ttf_measure(
                self.raw.as_ptr(),
                text.as_ptr().cast(),
                text.len(),
                wrap,
                &mut w,
                &mut h,
                &mut baseline,
            )
        };
        if !ok {
            return Err(native_error(&guard));
        }
        Ok(Metrics {
            width: dimension(w)?,
            height: dimension(h)?,
            baseline: dimension(baseline)?,
        })
    }

    pub fn has_glyph(&self, ch: char) -> bool {
        self.has_glyph_locked(ch, &lock_ttf())
    }

    fn has_glyph_locked(&self, ch: char, _guard: &TtfGuard) -> bool {
        // SAFETY: live font on the creating thread, valid Unicode scalar.
        unsafe { pipit_ttf_has(self.raw.as_ptr(), ch.into()) }
    }

    pub fn advance(&self, ch: char) -> Result<u32, Error> {
        let guard = lock_ttf();
        if !self.has_glyph_locked(ch, &guard) {
            return Err(Error::MissingGlyph(ch));
        }
        let mut step = 0;
        // SAFETY: the output is writable for this synchronous metrics call.
        if !unsafe { pipit_ttf_advance(self.raw.as_ptr(), ch.into(), &mut step) } {
            return Err(native_error(&guard));
        }
        dimension(step)
    }

    /// Render one Unicode scalar. The returned coverage borrows reusable
    /// scratch space; no SDL surface survives the call, including on error.
    pub fn rasterize(&mut self, ch: char) -> Result<Bitmap<'_>, Error> {
        self.render(ch, None)
    }

    pub(super) fn render(
        &mut self,
        ch: char,
        bearing: Option<&mut [i32; 2]>,
    ) -> Result<Bitmap<'_>, Error> {
        let guard = lock_ttf();
        if !self.has_glyph_locked(ch, &guard) {
            return Err(Error::MissingGlyph(ch));
        }
        let (mut w, mut h) = (0, 0);
        let bearing = bearing.map_or(ptr::null_mut(), |pair| pair.as_mut_ptr());
        // SAFETY: exclusive live font, disjoint outputs, bearing is null or two
        // writable ints for this synchronous call. Ownership taken below.
        let raw =
            unsafe { pipit_ttf_render(self.raw.as_ptr(), ch.into(), &mut w, &mut h, bearing) };
        let surface = Surface {
            raw: NonNull::new(raw).ok_or_else(|| native_error(&guard))?,
            guard,
        };
        let (width, height) = (dimension(w)?, dimension(h)?);
        let len = pixel_count(width, height)?;
        self.scratch.clear();
        self.scratch
            .try_reserve(len)
            .map_err(|_| Error::OutOfMemory)?;
        self.scratch.resize(len, 0);
        // SAFETY: the bridge checks capacity against surface dimensions and
        // writes synchronously; the guard releases the surface on every exit.
        if !unsafe { pipit_ttf_copy(surface.raw.as_ptr(), self.scratch.as_mut_ptr(), len) } {
            return Err(native_error(&surface.guard));
        }
        Ok(Bitmap {
            width,
            height,
            pixels: &self.scratch,
        })
    }
}

/// A caller-clipped text run. Invisible runs are not visited.
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    pub text: &'a str,
    pub visible: bool,
    pub alpha: u8,
}

/// A single-font atlas. Moving a font here does not end its host borrow.
///
/// ```compile_fail,E0505
/// use pipit_ui::text::{TextAtlas, TtfHost};
/// let host = TtfHost::new().unwrap();
/// let font = host.open_font(vec![0], 16.0).unwrap();
/// let atlas = TextAtlas::new(font, 64, 64).unwrap();
/// drop(host);
/// drop(atlas);
/// ```
///
/// ```compile_fail,E0515
/// use pipit_ui::text::{TextAtlas, TtfHost};
/// fn escape(bytes: Vec<u8>) -> TextAtlas<'static> {
///     let host = TtfHost::new().unwrap();
///     let font = host.open_font(bytes, 16.0).unwrap();
///     TextAtlas::new(font, 64, 64).unwrap()
/// }
/// ```
pub struct TextAtlas<'host> {
    font: Font<'host>,
    atlas: GlyphAtlas,
}

impl<'host> TextAtlas<'host> {
    pub fn new(font: Font<'host>, width: u32, height: u32) -> Result<Self, Error> {
        Ok(Self {
            font,
            atlas: GlyphAtlas::new(width, height)?,
        })
    }

    pub fn font(&self) -> &Font<'host> {
        &self.font
    }

    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }

    /// Submit all runs for a frame together. A failed miss leaves earlier
    /// writes dirty and previously pinned glyphs resident. Whitespace advances
    /// are a layout concern and need no bitmap.
    pub fn prepare(&mut self, runs: &[Run<'_>]) -> Result<(), Error> {
        let chars = runs
            .iter()
            .filter(|run| run.visible && run.alpha != 0)
            .flat_map(|run| run.text.chars())
            .filter(|ch| !ch.is_whitespace());
        let mut pins = self.atlas.begin_frame();
        for ch in chars.clone() {
            pins.pin(ch, true, 255);
        }
        let mut frame = pins.finish_pinning();
        for ch in chars {
            frame.ensure_glyph(ch, || self.font.rasterize(ch))?;
        }
        frame.end_frame();
        Ok(())
    }

    pub fn take_dirty_uploads(&mut self) -> Option<Upload<'_>> {
        self.atlas.take_dirty_uploads()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only the two test runners take this lock, not the worker threads.
    // Keep their assertions about the process-wide reference count isolated.
    static HOST_TESTS: Mutex<()> = Mutex::new(());

    fn count() -> i32 {
        let _guard = lock_ttf();
        // SAFETY: serialized read of the SDL_ttf reference count.
        unsafe { pipit_ttf_count() }
    }

    #[test]
    fn balanced_hosts_and_failed_open() {
        let _test = HOST_TESTS.lock().unwrap();
        let initial = count();
        let first = TtfHost::new().unwrap();
        let second = TtfHost::new().unwrap();
        assert_eq!(count(), initial + 2);
        assert_eq!(first.version(), 3_002_002);
        assert!(matches!(
            first.open_font(vec![0; 128], 12.0),
            Err(Error::Native(_))
        ));
        assert!(matches!(
            second.open_font(vec![1], f32::NAN),
            Err(Error::InvalidSize)
        ));
        drop(first);
        assert_eq!(count(), initial + 1);
        drop(second);
        assert_eq!(count(), initial);
    }

    #[test]
    fn concurrent_hosts_match_single_threaded_glyphs() {
        use std::{sync::Barrier, thread};

        let _test = HOST_TESTS.lock().unwrap();
        let initial = count();
        // A tiny two-glyph face keeps headless CI independent of installed fonts.
        let bytes = std::env::var_os("PIPIT_TEXT_FONT").map_or_else(
            || include_bytes!("../../tests/fixtures/av.bdf").to_vec(),
            |path| std::fs::read(path).unwrap(),
        );
        let sample = || {
            let host = TtfHost::new().unwrap();
            let mut font = host.open_font(bytes.clone(), 20.).unwrap();
            font.resize(24.).unwrap();
            let metrics = font.measure("AV", 0).unwrap();
            let advance = font.advance('A').unwrap();
            let kern = font.kerning('A', 'V');
            let glyph = font.rasterize('A').unwrap();
            assert!(glyph.pixels.iter().any(|&p| p != 0));
            (
                metrics,
                advance,
                kern,
                glyph.width,
                glyph.height,
                glyph.pixels.to_vec(),
            )
        };
        let expected = sample();
        const WORKERS: usize = 16;
        let start = Barrier::new(WORKERS);
        thread::scope(|scope| {
            for _ in 0..WORKERS {
                scope.spawn(|| {
                    start.wait();
                    for _ in 0..32 {
                        assert_eq!(sample(), expected);
                    }
                    let host = TtfHost::new().unwrap();
                    assert!(matches!(
                        host.open_font(vec![0; 128], 12.),
                        Err(Error::Native(message)) if !message.is_empty()
                    ));
                });
            }
        });
        assert_eq!(count(), initial);
    }
}
