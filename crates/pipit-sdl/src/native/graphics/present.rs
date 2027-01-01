use super::{Device, GraphicsDevice, Texture2D, ffi};
use crate::Error;
use crate::graphics::PresentOutcome;
use crate::sdl::{failure, success};
use crate::window::{Event, Window};
use std::rc::Rc;

/// The callback cannot move out or replace the underlying window. Even if
/// user code unwinds the claim is released before either owner can be dropped.
///
/// Offscreen and presenting callbacks cannot exchange transactions.
/// ```compile_fail,E0521
/// use pipit_gpu::{Error, GpuDevice, GpuTextureId, PresentDevice};
/// use pipit_sdl::graphics::{ClaimedWindow, GraphicsDevice};
/// fn exchange<'id>(a: &mut GraphicsDevice<'id>, b: &mut GraphicsDevice<'id>,
///     window: &mut ClaimedWindow<'_, 'id>, image: GpuTextureId) -> Result<(), Error> {
///     let _ = GpuDevice::frame(a, |fa| {
///         PresentDevice::frame_and_present(b, window, image, |fb| {
///             std::mem::swap(fa, fb);
///             Ok(())
///         })??;
///         Ok(())
///     })?;
///     Ok(())
/// }
/// ```
pub struct ClaimedWindow<'a, 'id> {
    window: &'a mut Window,
    device: Rc<Device>,
    identity: super::DeviceId,
    #[cfg(target_os = "android")]
    startup: Startup,
    _brand: super::Brand<'id>,
}

impl pipit_gpu::PresentTarget for ClaimedWindow<'_, '_> {
    fn device_id(&self) -> pipit_gpu::DeviceId {
        self.identity.clone().into()
    }
}

impl<'id> GraphicsDevice<'id> {
    pub fn claim_window<R>(
        &mut self,
        window: &mut Window,
        run: impl FnOnce(&mut Self, &mut ClaimedWindow<'_, 'id>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let device = self.queue.backend.clone();
        // SAFETY: exclusive window, both owners on the SDL main thread.
        success(
            unsafe { ffi::SDL_ClaimWindowForGPUDevice(device.raw(), window.raw()) },
            "claim GPU window",
        )?;
        let mut claimed = ClaimedWindow {
            window,
            device,
            identity: self.identity(),
            #[cfg(target_os = "android")]
            startup: Startup::Waiting,
            _brand: self.brand,
        };
        run(self, &mut claimed)
    }

    /// None means there is no dirty frame. Blitting from an RGBA8 intermediate
    /// keeps the drawing pipeline independent of swapchain format and resize.
    pub fn present_frame(
        &mut self,
        claimed: &mut ClaimedWindow<'_, 'id>,
        source: Option<&Texture2D<'id>>,
    ) -> Result<PresentOutcome, Error> {
        let window = claimed.window.raw();
        // SAFETY: active claim, main thread; never query a clean window.
        let visible = source.is_some() && unsafe { ffi::pipit_visible(window) };
        self.queue.present(source.is_some(), visible, |cmd| {
            let src = source.ok_or(Error::Graphics("missing presentation source"))?;
            if !src.blend_ready() {
                return Err(Error::Graphics("expected initialized color target"));
            }
            claimed.blit(cmd, &src.handle, src.size())
        })
    }
}

impl ClaimedWindow<'_, '_> {
    fn blit(
        &mut self,
        cmd: &mut crate::native::Command,
        source: &super::Owned<ffi::Texture>,
        [w, h]: [u32; 2],
    ) -> Result<bool, Error> {
        let window = self.window.raw();
        // SAFETY: validated source, exclusive claim. A positive return
        // commits the queue to submitting this command, never cancelling it.
        match unsafe { ffi::pipit_present(cmd.0.as_ptr(), window, source.raw(), w, h) } {
            -1 => Err(failure("acquire swapchain")),
            0 => Ok(false),
            _ => Ok(true),
        }
    }

    pub fn window(&self) -> &Window {
        self.window
    }

    /// Forward [`Window::set_logical_size`] without releasing the GPU claim or
    /// acquiring a drawable. Observe changes with [`Self::poll`] and
    /// `self.window().metrics()`; a hidden window remains unavailable for presentation.
    pub fn set_logical_size(&mut self, size: [i32; 2]) -> Result<(), Error> {
        self.window.set_logical_size(size)
    }

    pub fn title(&self) -> &str {
        self.window.title()
    }
    pub fn set_title(&mut self, title: &str) -> Result<(), Error> {
        self.window.set_title(title)
    }
    pub fn cursor_visible(&self) -> bool {
        self.window.cursor_visible()
    }
    pub fn set_cursor_visible(&mut self, visible: bool) -> Result<(), Error> {
        self.window.set_cursor_visible(visible)
    }

    pub fn wait(&mut self, timeout: std::time::Duration) -> Result<Option<Event>, Error> {
        self.window.wait(timeout)
    }
    pub fn poll(&mut self) -> Result<Option<Event>, Error> {
        self.window.poll()
    }
    pub fn set_ime(&mut self, enabled: bool) -> Result<(), Error> {
        self.window.set_ime(enabled)
    }
}

impl Drop for ClaimedWindow<'_, '_> {
    fn drop(&mut self) {
        // SAFETY: both retained through release; successful claim only.
        unsafe { ffi::SDL_ReleaseWindowFromGPUDevice(self.device.raw(), self.window.raw()) }
    }
}

impl<'id> GraphicsDevice<'id> {
    /// The swapchain is write-only. Capture the RGBA8 source, not the drawable;
    /// SDL_BlitGPUTexture converts channels to the swapchain's native BGRA order.
    pub fn present_texture(
        &mut self,
        claimed: &mut ClaimedWindow<'_, 'id>,
        id: super::GpuTextureId,
    ) -> Result<PresentOutcome, Error> {
        claimed.identity.check(self)?;
        let src = self.resources.present_source(id)?;
        let window = claimed.window.raw();
        // SAFETY: main-thread window with a live, exclusive claim.
        let visible = unsafe { ffi::pipit_visible(window) };
        self.queue.present(true, visible, |cmd| {
            claimed.blit(cmd, &src.handle, src.desc.size)
        })
    }
}

impl super::table::Resources<'_> {
    fn present_source(&self, id: super::GpuTextureId) -> Result<&super::table::Surface, Error> {
        let src = self.textures.get(id.key())?;
        src.contents.value()?;
        if src.desc.usage != super::TextureUsage::Color
            || src.desc.samples != super::SampleCount::One
            || src.desc.format != super::TextureFormat::Rgba8Unorm
        {
            return Err(Error::Graphics(
                "expected resolved RGBA8 presentation source",
            ));
        }
        Ok(src)
    }
}

impl<'id> GraphicsDevice<'id> {
    /// End the view and acquire the swapchain last, after all fallible encoding.
    /// Even when acquisition fails the offscreen view and captures are submitted.
    pub fn frame_and_present(
        &mut self,
        claimed: &mut ClaimedWindow<'_, 'id>,
        id: super::GpuTextureId,
        record: impl FnOnce(&mut super::Frame<'_, 'id>) -> Result<(), Error>,
    ) -> Result<Result<bool, Error>, Error> {
        self.record_and_present(claimed, id, |frame| record(&mut frame.inner))
    }

    pub(super) fn record_and_present<'f>(
        &'f mut self,
        claimed: &mut ClaimedWindow<'_, 'id>,
        id: super::GpuTextureId,
        record: impl for<'tx> FnOnce(
            &mut super::traits::TransactionFrame<'f, 'id, 'tx>,
        ) -> Result<(), Error>,
    ) -> Result<Result<bool, Error>, Error> {
        claimed.identity.check(self)?;
        let mut frame = self.begin_frame()?.record(record)?;
        frame.end_pass();
        let src = frame.resources.present_source(id)?;
        // SAFETY: the window is exclusively claimed on this thread.
        let visible = unsafe { ffi::pipit_visible(claimed.window.raw()) };
        let result = frame
            .tx
            .finish_present(visible, |cmd| claimed.blit(cmd, &src.handle, src.desc.size))?;
        #[cfg(target_os = "android")]
        claimed.startup.observe(&result, |event| match event {
            Ok(()) => crate::platform::android_startup_stage("first present submitted"),
            Err(error) => crate::platform::report_android_error(&error.to_string()),
        });
        Ok(result)
    }
}

#[cfg(any(test, target_os = "android"))]
enum Startup {
    Waiting,
    Reported,
    Presented,
}

#[cfg(any(test, target_os = "android"))]
impl Startup {
    // Preserve the first swapchain error before the 2D receipt reduces it to
    // a boolean. An unavailable drawable is normal, and recovery is possible.
    fn observe(&mut self, result: &Result<bool, Error>, report: impl FnOnce(Result<(), &Error>)) {
        match result {
            Err(error) if matches!(self, Self::Waiting) => {
                *self = Self::Reported;
                report(Err(error));
            }
            Ok(true) if !matches!(self, Self::Presented) => {
                *self = Self::Presented;
                report(Ok(()));
            }
            _ => {}
        }
    }
}

#[test]
fn first_present_ignores_unavailable_and_reports_one_failure_then_recovery() {
    let mut startup = Startup::Waiting;
    let failure = || Err(Error::Graphics("acquire swapchain"));
    let mut reports = Vec::new();
    for result in [
        Ok(false),
        failure(),
        failure(),
        Ok(false),
        Ok(true),
        Ok(true),
    ] {
        startup.observe(&result, |event| {
            reports.push(event.map_err(ToString::to_string))
        });
    }
    assert_eq!(reports, [Err("acquire swapchain".into()), Ok(())]);
}
