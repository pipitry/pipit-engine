use super::abi::*;
use super::{Composition, Event, Metrics, Mouse, Phase, SafeAreaInsets, TOUCH_MOUSE_ID};
use crate::Error;
use crate::sdl::{Subsystem, checked, failure, success};
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

unsafe extern "C" {
    fn pipit_window_hints(landscape: bool, trap_back: bool) -> bool;
    fn pipit_window_safe_area(window: *mut c_void, rect: *mut i32) -> bool;
    fn pipit_window(
        title: *const c_char,
        width: i32,
        height: i32,
        hidden: bool,
        fullscreen: bool,
    ) -> *mut c_void;
    fn pipit_set_window_size(window: *mut c_void, width: i32, height: i32) -> bool;
    fn pipit_watch_pressure(enable: bool) -> bool;
    fn pipit_take_pressure() -> bool;
    fn SDL_ShowCursor() -> bool;
    fn SDL_HideCursor() -> bool;
    fn SDL_CursorVisible() -> bool;
    fn SDL_SetWindowTitle(window: *mut c_void, title: *const c_char) -> bool;
    fn SDL_GetWindowID(window: *mut c_void) -> u32;
    fn SDL_GetWindowSize(window: *mut c_void, w: *mut i32, h: *mut i32) -> bool;
    fn SDL_GetWindowSizeInPixels(window: *mut c_void, w: *mut i32, h: *mut i32) -> bool;
    fn SDL_GetWindowDisplayScale(window: *mut c_void) -> f32;
    fn SDL_StartTextInput(window: *mut c_void) -> bool;
    fn SDL_StopTextInput(window: *mut c_void) -> bool;
    fn SDL_PollEvent(event: *mut Raw) -> bool;
    fn SDL_WaitEventTimeout(event: *mut Raw, timeout: i32) -> bool;
    fn SDL_DestroyWindow(window: *mut c_void);
}

// SDL_PollEvent drains a process-wide queue. Reject competing owners even on
// the same thread; the lease also rolls back partial window construction.
static CLAIMED: AtomicBool = AtomicBool::new(false);
struct Lease;

impl Drop for Lease {
    fn drop(&mut self) {
        CLAIMED.store(false, Ordering::Release);
    }
}

/// Startup preferences. The default leaves OS hints alone and creates a resizable window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowOptions {
    pub fullscreen: bool,
    pub landscape: bool,
    pub trap_back: bool,
}

/// A single SDL main-thread window and its exclusive event pump.
pub struct Window {
    raw: NonNull<c_void>,
    id: u32,
    ime: bool,
    pub(super) background: bool,
    pub(super) epoch: u64,
    title: String,
    _video: Subsystem,
    _lease: Lease,
}

/// Reserved attachment point for a native Metal view or presentation surface.
/// No native view is created and the exclusive borrow cannot outlive its owner.
///
/// ```compile_fail,E0505
/// use pipit_sdl::window::Window;
/// fn detach(mut window: Window) {
///     let surface = window.surface();
///     drop(window);
///     let _ = surface.window_id();
/// }
/// ```
pub struct Surface<'a> {
    owner: &'a mut Window,
}

impl Surface<'_> {
    pub fn window_id(&self) -> u32 {
        self.owner.id
    }
}

impl Window {
    /// Only one event pump may be live. `hidden` never maps the window.
    ///
    /// ```standalone_crate
    /// use pipit_sdl::window::Window;
    /// # if std::env::var("SDL_VIDEO_DRIVER").as_deref() != Ok("dummy") { return Ok(()); }
    /// let mut w = Window::new("Scene", [160, 90], true)?;
    /// assert_eq!(w.title(), "Scene");
    /// w.set_title("New scene")?;
    /// assert!(w.set_title("bad\0name").is_err());
    /// assert_eq!(w.title(), "New scene");
    /// for visible in [false, true] {
    ///     w.set_cursor_visible(visible)?;
    ///     assert_eq!(w.cursor_visible(), visible);
    /// }
    /// # Ok::<(), pipit_sdl::Error>(())
    /// ```
    pub fn new(title: &str, size: [i32; 2], hidden: bool) -> Result<Self, Error> {
        Self::with_options(title, size, hidden, WindowOptions::default())
    }

    pub fn with_options(
        title: &str,
        size: [i32; 2],
        hidden: bool,
        options: WindowOptions,
    ) -> Result<Self, Error> {
        let [w, h] = super::logical_size(size, "create window")?;
        let invalid = |detail: &str| Error::Driver {
            operation: "create window",
            detail: detail.into(),
        };
        let c_title = CString::new(title).map_err(|_| invalid("NUL in title"))?;
        if !compatible(TOUCH_MOUSE_ID) {
            return Err(invalid("SDL event ABI mismatch"));
        }
        if CLAIMED.swap(true, Ordering::Acquire) {
            return Err(invalid("event pump already in use"));
        }
        let lease = Lease;
        // SAFETY: the exclusive pump owns startup; hints precede video initialization.
        success(
            unsafe { pipit_window_hints(options.landscape, options.trap_back) },
            "set window hints",
        )?;
        let video = Subsystem::video()?;
        // SAFETY: on the main thread; SDL copies the title during the call.
        let raw = checked(
            unsafe { pipit_window(c_title.as_ptr(), w, h, hidden, options.fullscreen) },
            "create window",
        )?;
        // SAFETY: the new window is live. Establish RAII before checking the ID.
        let id = unsafe { SDL_GetWindowID(raw.as_ptr()) };
        let window = Self {
            raw,
            id,
            ime: false,
            background: false,
            epoch: 0,
            title: title.to_owned(),
            _video: video,
            _lease: lease,
        };
        if id == 0 {
            return Err(failure("query window ID"));
        }
        // SAFETY: one process-wide pump, video is live until Window::drop.
        success(
            unsafe { pipit_watch_pressure(true) },
            "watch memory pressure",
        )?;
        Ok(window)
    }

    pub(crate) fn raw(&self) -> *mut c_void {
        self.raw.as_ptr()
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    /// The last title accepted by SDL. There are no mutable raw window loans.
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn set_title(&mut self, title: &str) -> Result<(), Error> {
        let raw = CString::new(title).map_err(|_| Error::Driver {
            operation: "set window title",
            detail: "NUL in title".into(),
        })?;
        // SAFETY: SDL copies the string; the window is live on its owning thread.
        success(
            unsafe { SDL_SetWindowTitle(self.raw.as_ptr(), raw.as_ptr()) },
            "set window title",
        )?;
        title.clone_into(&mut self.title);
        Ok(())
    }

    pub fn cursor_visible(&self) -> bool {
        // SAFETY: the video subsystem and single main-thread pump are live.
        unsafe { SDL_CursorVisible() }
    }

    pub fn set_cursor_visible(&mut self, visible: bool) -> Result<(), Error> {
        // SAFETY: exclusive main-thread video owner.
        apply_cursor(visible, || unsafe {
            if visible {
                SDL_ShowCursor()
            } else {
                SDL_HideCursor()
            }
        })
    }

    pub fn surface(&mut self) -> Surface<'_> {
        Surface { owner: self }
    }

    fn scale(&self) -> Result<f32, Error> {
        // SAFETY: window remains live on the SDL main thread.
        let scale = unsafe { SDL_GetWindowDisplayScale(self.raw.as_ptr()) };
        display_scale(scale, cfg!(target_os = "android"))
            .ok_or_else(|| failure("query display scale"))
    }

    /// Request a new client size in logical units, not drawable pixels.
    /// Both dimensions must be positive. An SDL failure returns [`Error::Driver`]
    /// with the diagnostic from `SDL_GetError`.
    ///
    /// `SDL_SetWindowSize` does not show a hidden window or wait for the change.
    /// The window manager may delay, constrain or ignore the request. Use
    /// [`Self::poll`] for [`Event::Resized`] and [`Event::PixelSize`], and
    /// [`Self::metrics`] for the actual dimensions, even on a headless driver.
    pub fn set_logical_size(&mut self, size: [i32; 2]) -> Result<(), Error> {
        let [w, h] = super::logical_size(size, "resize window")?;
        // SAFETY: exclusive live window on the SDL main thread, positive SDL ints.
        success(
            unsafe { pipit_set_window_size(self.raw.as_ptr(), w, h) },
            "resize window",
        )
    }

    pub fn metrics(&self) -> Result<Metrics, Error> {
        let (mut w, mut h, mut pw, mut ph) = (0, 0, 0, 0);
        // SAFETY: live window, distinct stack locations for each output pair.
        unsafe {
            success(
                SDL_GetWindowSize(self.raw.as_ptr(), &mut w, &mut h),
                "query logical size",
            )?;
            success(
                SDL_GetWindowSizeInPixels(self.raw.as_ptr(), &mut pw, &mut ph),
                "query pixel size",
            )?;
        }
        Ok(Metrics {
            logical: [w, h],
            pixels: [pw, ph],
            scale: self.scale()?,
        })
    }

    /// Query alongside metrics on startup and after pumping events. SDL's client
    /// rect is relative to GetWindowSize, not GetWindowSizeInPixels.
    pub fn safe_area(&self, metrics: Metrics) -> Result<SafeAreaInsets, Error> {
        let mut rect = [0; 4];
        // SAFETY: the window is live on its owning thread; rect has four writable ints.
        success(
            unsafe { pipit_window_safe_area(self.raw.as_ptr(), rect.as_mut_ptr()) },
            "query window safe area",
        )?;
        Ok(SafeAreaInsets::from_rect(metrics.logical, rect))
    }

    pub fn set_ime(&mut self, enabled: bool) -> Result<(), Error> {
        if enabled != self.ime {
            let change = if enabled {
                SDL_StartTextInput
            } else {
                SDL_StopTextInput
            };
            // SAFETY: exclusive owner, always on the main thread.
            success(unsafe { change(self.raw.as_ptr()) }, "change text input")?;
            self.ime = enabled;
        }
        Ok(())
    }

    /// Wait on the owning thread. SDL leaves the event queued for poll when
    /// the destination is null; filtering and string ownership stay in poll.
    pub fn wait(&mut self, timeout: std::time::Duration) -> Result<Option<Event>, Error> {
        let start = std::time::Instant::now();
        loop {
            // A platform memory warning can reach the watch without a queued event.
            if let Some(e) = self.poll()? {
                return Ok(Some(e));
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Ok(None);
            }
            let ms = remaining
                .as_nanos()
                .div_ceil(1_000_000)
                .min(i32::MAX as u128) as i32;
            // SAFETY: sole main-thread pump, null requests a non-consuming wait.
            if !unsafe { SDL_WaitEventTimeout(std::ptr::null_mut(), ms) } {
                return self.poll();
            }
        }
    }
    /// Nonblocking. Ignore unrelated events, but never mistake a filtered
    /// event for an empty queue. Copy SDL-managed UTF-8 before the next pump.
    pub fn poll(&mut self) -> Result<Option<Event>, Error> {
        // SAFETY: atomic exchange only. The watcher coalesces bursts; the
        // queued copy of SDL_EVENT_LOW_MEMORY is deliberately ignored.
        if unsafe { pipit_take_pressure() } {
            return Ok(Some(Event::LowMemory));
        }
        let mut raw = Raw { bytes: [0; 128] };
        // SAFETY: compatible() verified the union; this is the sole pump.
        while unsafe { SDL_PollEvent(&mut raw) } {
            // SAFETY: successful poll initialized the arm described by kind;
            // all event-owned strings are still valid until the next poll.
            if let Some(event) = unsafe { self.decode(&raw)? }
                && !event.synthetic_mouse()
            {
                if let Event::Background(active) = event {
                    self.background = active;
                }
                if restore_cursor(&event) && !self.cursor_visible() {
                    self.set_cursor_visible(true)?;
                }
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    unsafe fn decode(&self, raw: &Raw) -> Result<Option<Event>, Error> {
        let mouse = |which, position, action| Event::Mouse {
            device: which,
            position,
            action,
        };
        // SAFETY: only inspect the SDL variant selected by its verified tag.
        let (window, event) = unsafe {
            match raw.kind {
                QUIT | TERMINATING => return Ok(Some(Event::Close)),
                WILL_BACKGROUND | BACKGROUND => return Ok(Some(Event::Background(true))),
                FOREGROUND => return Ok(Some(Event::Background(false))),
                SHOWN | HIDDEN | EXPOSED | RESIZED | PIXELS | MINIMIZED | MAXIMIZED | RESTORED
                | FOCUS_GAINED | FOCUS_LOST | CLOSE | DISPLAY | SCALE | SAFE_AREA | OCCLUDED => {
                    let e = raw.window;
                    if e.window != self.id {
                        return Ok(None);
                    }
                    let event = match raw.kind {
                        SHOWN | HIDDEN => Event::Hidden(raw.kind == HIDDEN),
                        EXPOSED | OCCLUDED => Event::Occluded(raw.kind == OCCLUDED),
                        RESIZED => Event::Resized(e.size),
                        PIXELS => Event::PixelSize(e.size),
                        MINIMIZED | MAXIMIZED | RESTORED => Event::Minimized(raw.kind == MINIMIZED),
                        FOCUS_GAINED | FOCUS_LOST => Event::Focus(raw.kind == FOCUS_GAINED),
                        // Wake reactive hosts even on a 180-degree rotation with unchanged size/DPI.
                        DISPLAY | SCALE | SAFE_AREA => Event::Scale(self.scale()?),
                        _ => Event::Close,
                    };
                    return Ok(Some(event));
                }
                KEY_DOWN | KEY_UP => {
                    let e = raw.key;
                    (
                        e.window,
                        Event::Key {
                            device: e.which,
                            scan: e.scan,
                            key: e.key,
                            modifiers: e.modifiers,
                            down: raw.kind == KEY_DOWN,
                            repeat: e.repeat != 0,
                        },
                    )
                }
                TEXT => (raw.text.window, Event::Text(copy_text(raw.text.text))),
                EDITING => {
                    let e = raw.edit;
                    (
                        e.input.window,
                        Event::Editing(Composition {
                            text: copy_text(e.input.text),
                            start: e.start,
                            length: e.length,
                        }),
                    )
                }
                MOTION => {
                    let e = raw.motion;
                    (
                        e.window,
                        mouse(e.which, e.position, Mouse::Motion { delta: e.delta }),
                    )
                }
                BUTTON_DOWN | BUTTON_UP => {
                    let e = raw.button;
                    (
                        e.window,
                        mouse(
                            e.which,
                            e.position,
                            Mouse::Button {
                                button: e.button,
                                down: raw.kind == BUTTON_DOWN,
                                clicks: e.clicks,
                            },
                        ),
                    )
                }
                WHEEL => {
                    let e = raw.wheel;
                    let delta = if e.direction == FLIPPED {
                        e.delta.map(|x| -x)
                    } else {
                        e.delta
                    };
                    (e.window, mouse(e.which, e.position, Mouse::Wheel { delta }))
                }
                DOWN | MOVE | UP | CANCEL => {
                    let e = raw.touch;
                    let phase = match raw.kind {
                        DOWN => Phase::Down,
                        MOVE => Phase::Move,
                        UP => Phase::Up,
                        _ => Phase::Cancel,
                    };
                    (
                        e.window,
                        Event::Touch {
                            device: e.device,
                            finger: e.finger,
                            phase,
                            position: e.position,
                            delta: e.delta,
                            pressure: e.pressure,
                        },
                    )
                }
                _ => return Ok(None),
            }
        };
        Ok((window == self.id || window == 0).then_some(event))
    }
}

unsafe fn copy_text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: caller passes a current SDL text event's NUL-terminated string.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

fn display_scale(scale: f32, android: bool) -> Option<f32> {
    // SDL derives density from pixel width / logical width. During an Android
    // surface change both can be zero. Keep reporting the real (empty) size
    // so the host skips presentation and re-queries on the next frame.
    if scale.is_finite() && scale > 0. {
        Some(scale)
    } else {
        android.then_some(1.)
    }
}

fn apply_cursor(visible: bool, change: impl FnOnce() -> bool) -> Result<(), Error> {
    success(
        change(),
        if visible {
            "show cursor"
        } else {
            "hide cursor"
        },
    )
}

pub(super) fn restore_cursor(event: &Event) -> bool {
    matches!(
        event,
        Event::Focus(false)
            | Event::Background(true)
            | Event::Close
            | Event::Hidden(true)
            | Event::Minimized(true)
    )
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: unregister before releasing the exclusive video lease.
        unsafe { pipit_watch_pressure(false) };
        if !self.cursor_visible() {
            let _ = self.set_cursor_visible(true);
        }
        let _ = self.set_ime(false);
        // SAFETY: unique window, no surface borrow survives, video still held.
        unsafe { SDL_DestroyWindow(self.raw.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_surface_transition_does_not_abort_poll_or_metrics() {
        for invalid in [f32::NAN, 0., f32::INFINITY, -1.] {
            assert_eq!(display_scale(invalid, true), Some(1.));
            assert_eq!(display_scale(invalid, false), None);
        }
        assert_eq!(display_scale(2.75, true), Some(2.75));
    }

    #[test]
    fn change_cursor_reports_the_immediate_driver_error() {
        assert!(matches!(
            apply_cursor(false, || false),
            Err(Error::Driver {
                operation: "hide cursor",
                ..
            })
        ));
        assert_eq!(apply_cursor(true, || true), Ok(()));
    }
}
