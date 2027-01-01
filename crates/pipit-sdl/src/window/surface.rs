use super::{Event, Metrics, Window, handles::Handles};
use crate::Error;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use std::{cell::RefCell, time::Duration};

/// Exclusive main-thread attachment. A retained Android window can become
/// obsolete even while the allocation is alive. On replacement, leave the
/// presentation scope, drop this lease and acquire a new epoch.
///
/// ```compile_fail,E0505
/// use pipit_sdl::window::Window;
/// fn detach(mut w: Window) -> Result<(), pipit_sdl::Error> {
///     let lease = w.native_surface()?;
///     drop(w);
///     drop(lease);
///     Ok(())
/// }
/// ```
/// The window must also outlive implicit destruction after the last use.
/// ```compile_fail,E0505
/// fn early_drop(mut w: pipit_sdl::window::Window) -> Result<(), pipit_sdl::Error> {
///     let lease = w.native_surface()?;
///     let _ = lease.epoch();
///     drop(w);
///     Ok(())
/// }
/// ```
/// ```compile_fail,E0499
/// fn overlap(mut w: pipit_sdl::window::Window) -> Result<(), pipit_sdl::Error> {
///     let lease = w.native_surface()?;
///     let _ = lease.epoch();
///     let _second = w.native_surface()?;
///     Ok(())
/// }
/// ```
/// ```compile_fail,E0277
/// fn send<T: Send>() {}
/// send::<pipit_sdl::window::NativeSurface<'static>>();
/// ```
/// ```compile_fail,E0277
/// fn share<T: Sync>() {}
/// share::<pipit_sdl::window::NativeSurface<'static>>();
/// ```
pub struct NativeSurface<'w> {
    handles: Handles,
    owner: &'w mut Window,
    epoch: u64,
}

// Keep the exclusive owner borrow live through dropck, not just through
// the last use. Handles (which carries no lifetime) then releases the view.
impl Drop for NativeSurface<'_> {
    fn drop(&mut self) {}
}

impl Window {
    pub fn native_surface(&mut self) -> Result<NativeSurface<'_>, Error> {
        let epoch = self
            .epoch
            .checked_add(1)
            .ok_or(Error::Graphics("window epoch exhausted"))?;
        let handles = Handles::acquire(self)?;
        self.epoch = epoch;
        Ok(NativeSurface {
            handles,
            owner: self,
            epoch,
        })
    }
}

impl HasWindowHandle for NativeSurface<'_> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        if !self.handles.current(self.owner) {
            return Err(HandleError::Unavailable);
        }
        Ok(self.handles.window())
    }
}
impl HasDisplayHandle for NativeSurface<'_> {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(self.handles.display())
    }
}

impl NativeSurface<'_> {
    /// Borrow the stable handles and the event pump separately. A renderer
    /// can now hold a shared handle loan while the main thread pumps events.
    pub fn host(&mut self) -> WindowHost<'_> {
        WindowHost {
            handles: &self.handles,
            owner: RefCell::new(self.owner),
        }
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn window(&self) -> &Window {
        self.owner
    }
    pub fn metrics(&self) -> Result<Metrics, Error> {
        self.owner.metrics()
    }
    pub fn visible(&self) -> bool {
        self.handles.visible(self.owner)
    }
    /// Physical drawable extent. A stale Android lease must not silently
    /// continue presenting to a replacement native window.
    pub fn drawable_size(&self) -> Result<[u32; 2], Error> {
        self.handles.drawable_size(self.owner)
    }
    pub fn set_logical_size(&mut self, size: [i32; 2]) -> Result<(), Error> {
        self.owner.set_logical_size(size)
    }
    pub fn title(&self) -> &str {
        self.owner.title()
    }
    pub fn set_title(&mut self, title: &str) -> Result<(), Error> {
        self.owner.set_title(title)
    }
    pub fn cursor_visible(&self) -> bool {
        self.owner.cursor_visible()
    }
    pub fn set_cursor_visible(&mut self, visible: bool) -> Result<(), Error> {
        self.owner.set_cursor_visible(visible)
    }
    pub fn poll(&mut self) -> Result<Option<Event>, Error> {
        self.owner.poll()
    }
    pub fn wait(&mut self, timeout: Duration) -> Result<Option<Event>, Error> {
        self.owner.wait(timeout)
    }
    pub fn set_ime(&mut self, enabled: bool) -> Result<(), Error> {
        self.owner.set_ime(enabled)
    }
}

/// Shared, non-Send control proxy. Only the pump is interior mutable, never
/// the borrowed handle owner. No borrow crosses a call into application code.
pub struct WindowHost<'w> {
    handles: &'w Handles,
    owner: RefCell<&'w mut Window>,
}

impl HasWindowHandle for WindowHost<'_> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        if !self.handles.current(&self.owner.borrow()) {
            return Err(HandleError::Unavailable);
        }
        Ok(self.handles.window())
    }
}
impl HasDisplayHandle for WindowHost<'_> {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(self.handles.display())
    }
}
impl WindowHost<'_> {
    pub fn drawable_size(&self) -> Result<[u32; 2], Error> {
        self.handles.drawable_size(&self.owner.borrow())
    }
    pub fn metrics(&self) -> Result<Metrics, Error> {
        self.owner.borrow().metrics()
    }
    pub fn set_logical_size(&self, size: [i32; 2]) -> Result<(), Error> {
        self.owner.borrow_mut().set_logical_size(size)
    }
    pub fn title(&self) -> String {
        self.owner.borrow().title().to_owned()
    }
    pub fn set_title(&self, title: &str) -> Result<(), Error> {
        self.owner.borrow_mut().set_title(title)
    }
    pub fn cursor_visible(&self) -> bool {
        self.owner.borrow().cursor_visible()
    }
    pub fn set_cursor_visible(&self, visible: bool) -> Result<(), Error> {
        self.owner.borrow_mut().set_cursor_visible(visible)
    }
    pub fn poll(&self) -> Result<Option<Event>, Error> {
        self.owner.borrow_mut().poll()
    }
    pub fn wait(&self, timeout: Duration) -> Result<Option<Event>, Error> {
        self.owner.borrow_mut().wait(timeout)
    }
    pub fn set_ime(&self, enabled: bool) -> Result<(), Error> {
        self.owner.borrow_mut().set_ime(enabled)
    }
}
