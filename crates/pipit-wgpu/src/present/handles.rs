use super::*;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// Both paths keep the *same shared borrow* for the whole surface lifetime.
/// No pointer into a movable inline owner or temporary callback is retained.
#[allow(
    unsafe_code,
    reason = "wgpu requires Send + Sync on its owning constructor"
)]
pub(super) fn local<'w, H: HasDisplayHandle + HasWindowHandle>(
    instance: &w::Instance,
    host: &'w H,
) -> Result<w::Surface<'w>, Error> {
    // SAFETY: RWH guarantees live pointer fields throughout the shared loan.
    // The result is bounded by that loan, including on recreation. The instance
    // has no conflicting display. WgpuTarget is !Send + !Sync and drops its
    // private Surface before the lease; no drawable escapes the owning thread.
    // The SDL host only mutates event state, not the retained native objects.
    unsafe {
        let raw = w::SurfaceTargetUnsafe::from_display_and_window(host, host)
            .map_err(|e| driver("borrow window handles", e))?;
        instance.create_surface_unsafe(raw)
    }
    .map_err(|e| driver("create native surface", e))
}

pub(super) fn shared<'w, H: HasDisplayHandle + HasWindowHandle + Send + Sync>(
    instance: &w::Instance,
    host: &'w H,
) -> Result<w::Surface<'w>, Error> {
    instance
        .create_surface(host)
        .map_err(|e| driver("create shared surface", e))
}
