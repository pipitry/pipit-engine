use super::Window;
use crate::{Error, sdl};
use raw_window_handle as r;
use std::ffi::c_void;
use std::ptr::NonNull;

#[repr(C)]
#[derive(Default)]
struct Raw {
    view: *mut c_void,
    display: *mut c_void,
    screen: i64,
    xid: i64,
}

unsafe extern "C" {
    fn pipit_native_handles(window: *mut c_void, out: *mut Raw) -> bool;
    fn pipit_native_release(view: *mut c_void);
    fn pipit_native_visible(window: *mut c_void) -> bool;
    #[cfg(target_os = "android")]
    fn pipit_native_current(window: *mut c_void) -> usize;
    #[cfg(target_os = "android")]
    fn SDL_GetVersion() -> i32;
}

pub(super) struct Handles {
    raw: Raw,
    window: r::RawWindowHandle,
    display: r::RawDisplayHandle,
}

impl Handles {
    pub fn acquire(owner: &Window) -> Result<Self, Error> {
        if !sdl::on_main_thread() || owner.background {
            return Err(Error::Graphics(
                "native surface requires a foreground owner thread",
            ));
        }
        #[cfg(target_os = "android")]
        // SAFETY: SDL's thread-safe packed version query has no preconditions.
        android_version(unsafe { SDL_GetVersion() })?;
        let mut raw = Raw::default();
        // SAFETY: exclusive SDL pump and live video subsystem; writable C layout.
        sdl::success(
            unsafe { pipit_native_handles(owner.raw(), &mut raw) },
            "acquire native window",
        )?;
        let (window, display) = raw.convert()?;
        Ok(Self {
            raw,
            window,
            display,
        })
    }

    pub fn current(&self, owner: &Window) -> bool {
        if owner.background {
            return false;
        }
        #[cfg(target_os = "android")]
        // SAFETY: our own retained reference stays valid during the comparison.
        if !android_current(self.raw.view.addr(), unsafe {
            pipit_native_current(owner.raw())
        }) {
            return false;
        }
        true
    }

    pub fn drawable_size(&self, owner: &Window) -> Result<[u32; 2], Error> {
        if owner.background {
            return Ok([0; 2]);
        }
        if !self.current(owner) {
            return Err(Error::Graphics(
                "native window changed; renew surface lease",
            ));
        }
        // SAFETY: live window on the same thread as the lease.
        if !unsafe { pipit_native_visible(owner.raw()) } {
            return Ok([0; 2]);
        }
        Ok(owner.metrics()?.pixels.map(|n| n.max(0) as u32))
    }

    pub fn visible(&self, owner: &Window) -> bool {
        // SAFETY: only called with our live owner on the main thread.
        self.current(owner) && unsafe { pipit_native_visible(owner.raw()) }
    }

    pub fn window(&self) -> r::WindowHandle<'_> {
        // SAFETY: Handles is private to the exclusive lease. Its retained view
        // (or SDL-owned HWND/wl_surface) survives every borrow of the lease.
        unsafe { r::WindowHandle::borrow_raw(self.window) }
    }
    pub fn display(&self) -> r::DisplayHandle<'_> {
        // SAFETY: the video subsystem outlives the window and all its leases.
        unsafe { r::DisplayHandle::borrow_raw(self.display) }
    }
}

impl Drop for Handles {
    fn drop(&mut self) {
        // SAFETY: !Send; release the one retained Metal view or Android reference
        // while the underlying SDL window is still exclusively borrowed.
        unsafe { pipit_native_release(self.raw.view) }
    }
}

impl Raw {
    fn convert(&self) -> Result<(r::RawWindowHandle, r::RawDisplayHandle), Error> {
        let invalid = Error::Graphics("missing or invalid native window property");
        let view = NonNull::new(self.view);
        let display = NonNull::new(self.display);
        // Use cfg! so the checked conversions for all platforms build on every host.
        if cfg!(target_os = "linux") {
            let display = display.ok_or(Error::Graphics("missing native display"))?;
            if let Some(surface) = view {
                return Ok((
                    r::WaylandWindowHandle::new(surface).into(),
                    r::WaylandDisplayHandle::new(display).into(),
                ));
            }
            return xlib(display, self.screen, self.xid);
        }
        let view = view.ok_or(invalid)?;
        if cfg!(target_os = "macos") {
            Ok((
                r::AppKitWindowHandle::new(view).into(),
                r::AppKitDisplayHandle::new().into(),
            ))
        } else if cfg!(target_os = "ios") {
            Ok((
                r::UiKitWindowHandle::new(view).into(),
                r::UiKitDisplayHandle::new().into(),
            ))
        } else if cfg!(target_os = "android") {
            Ok((
                r::AndroidNdkWindowHandle::new(view).into(),
                r::AndroidDisplayHandle::new().into(),
            ))
        } else if cfg!(target_os = "windows") {
            // Pointer-sized signed bit patterns, never narrowed through a C long.
            let mut hwnd = r::Win32WindowHandle::new(view.addr().cast_signed());
            hwnd.hinstance = Some(
                display
                    .ok_or(Error::Graphics("missing HINSTANCE"))?
                    .addr()
                    .cast_signed(),
            );
            Ok((hwnd.into(), r::WindowsDisplayHandle::new().into()))
        } else {
            Err(Error::Graphics("unsupported native window platform"))
        }
    }
}

fn xlib(
    display: NonNull<c_void>,
    screen: i64,
    xid: i64,
) -> Result<(r::RawWindowHandle, r::RawDisplayHandle), Error> {
    let screen = i32::try_from(screen)
        .ok()
        .filter(|s| *s >= 0)
        .ok_or(Error::Graphics("invalid X screen"))?;
    let xid = u32::try_from(xid)
        .ok()
        .filter(|id| *id != 0)
        .ok_or(Error::Graphics("invalid XID"))?;
    Ok((
        r::XlibWindowHandle::new(xid.into()).into(),
        r::XlibDisplayHandle::new(Some(display), screen).into(),
    ))
}

#[cfg(any(test, target_os = "android"))]
fn android_version(version: i32) -> Result<(), Error> {
    if version < 3_004_022 {
        return Err(Error::Graphics(
            "Android native window leases require SDL >= 3.4.22",
        ));
    }
    Ok(())
}

#[cfg(any(test, target_os = "android"))]
fn android_current(retained: usize, property: usize) -> bool {
    property != 0 && retained == property
}

#[test]
fn android_requires_audited_runtime_and_same_live_property() {
    for v in [3_004_012, 3_004_013, 3_004_021] {
        assert!(android_version(v).is_err());
    }
    for v in [3_004_022, 3_005_000] {
        assert!(android_version(v).is_ok());
    }
    let [first, replacement] = [1, 2];
    assert!(android_current(first, first));
    assert!(!android_current(first, 0));
    assert!(!android_current(first, replacement));
    assert!(android_current(replacement, replacement));
}

#[test]
fn rejects_incomplete_properties_and_truncation() {
    let display = NonNull::dangling();
    assert!(Raw::default().convert().is_err());
    assert!(xlib(display, 0, 1).is_ok());
    for (screen, xid) in [(-1, 1), (i64::MAX, 1), (1, 0), (1, -1), (1, 1 << 32)] {
        assert!(xlib(display, screen, xid).is_err());
    }
}
