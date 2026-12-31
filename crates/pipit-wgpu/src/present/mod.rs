use super::*;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::ops::{Deref, DerefMut};

mod blit;
mod configure;
mod handles;
mod recovery;
mod surface;
#[cfg(test)]
mod tests;

/// A main-thread presentation loan. No drawable, surface or mutable host is
/// returned to the caller. On Android, renew the loan after window replacement.
///
/// ```compile_fail,E0277
/// fn send<T: Send>() {}
/// send::<pipit_wgpu::WgpuTarget<'static>>();
/// ```
/// ```compile_fail,E0277
/// fn share<T: Sync>() {}
/// share::<pipit_wgpu::WgpuTarget<'static>>();
/// ```
pub struct WgpuTarget<'w> {
    // Field order is deliberate: surface before host loan. The actual SDL
    // view/Android reference is further protected by the outer Rust borrow.
    surface: Option<w::Surface<'w>>,
    lease: Box<dyn Lease<'w> + 'w>,
    instance: w::Instance,
    id: DeviceId,
    configured: Option<[u32; 2]>,
    blit: Option<blit::Blit>,
}

trait Lease<'w> {
    fn size(&self) -> Result<[u32; 2], Error>;
    fn create(&self, instance: &w::Instance) -> Result<w::Surface<'w>, Error>;
}
struct Loan<'w, H, F> {
    host: &'w H,
    size: F,
    create: fn(&w::Instance, &'w H) -> Result<w::Surface<'w>, Error>,
}
impl<'w, H, F: Fn(&H) -> Result<[u32; 2], Error>> Lease<'w> for Loan<'w, H, F> {
    fn size(&self) -> Result<[u32; 2], Error> {
        (self.size)(self.host)
    }
    fn create(&self, instance: &w::Instance) -> Result<w::Surface<'w>, Error> {
        (self.create)(instance, self.host)
    }
}

/// Typed access to the host's shared control proxy (e.g. host().poll(),
/// wait, metrics, logical resize, title, cursor and IME). Coerces to the
/// backend-independent PresentDevice target without a dependency on SDL.
pub struct HostedTarget<'w, H> {
    target: WgpuTarget<'w>,
    host: &'w H,
}
impl<H> PresentTarget for HostedTarget<'_, H> {
    fn device_id(&self) -> DeviceId {
        self.target.device_id()
    }
}
impl<H> HostedTarget<'_, H> {
    pub fn host(&self) -> &H {
        self.host
    }
}
impl<'w, H> Deref for HostedTarget<'w, H> {
    type Target = WgpuTarget<'w>;
    fn deref(&self) -> &Self::Target {
        &self.target
    }
}
impl<H> DerefMut for HostedTarget<'_, H> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.target
    }
}
impl PresentTarget for WgpuTarget<'_> {
    fn device_id(&self) -> DeviceId {
        self.id.clone()
    }
}
impl WgpuTarget<'_> {
    pub fn drawable_size(&self) -> Result<[u32; 2], Error> {
        self.lease.size()
    }
}

impl GraphicsDevice {
    /// Borrow a main-thread host. The size callback must report physical pixels
    /// and return zero for hidden/suspended windows. It runs only after recording.
    pub fn with_surface<'w, H: HasWindowHandle + HasDisplayHandle, R>(
        config: DeviceConfig,
        host: &'w H,
        size: impl Fn(&H) -> Result<[u32; 2], Error> + 'w,
        run: impl FnOnce(&mut Self, &mut HostedTarget<'w, H>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        Self::hosted(
            config,
            Loan {
                host,
                size,
                create: handles::local,
            },
            run,
        )
    }
    /// Use wgpu's safe constructor for a thread-safe host.
    pub fn with_shared_surface<'w, H: HasWindowHandle + HasDisplayHandle + Send + Sync, R>(
        config: DeviceConfig,
        host: &'w H,
        size: impl Fn(&H) -> Result<[u32; 2], Error> + 'w,
        run: impl FnOnce(&mut Self, &mut HostedTarget<'w, H>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        Self::hosted(
            config,
            Loan {
                host,
                size,
                create: handles::shared,
            },
            run,
        )
    }
    fn hosted<'w, H, F: Fn(&H) -> Result<[u32; 2], Error> + 'w, R>(
        config: DeviceConfig,
        loan: Loan<'w, H, F>,
        run: impl FnOnce(&mut Self, &mut HostedTarget<'w, H>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        config.validate()?;
        let instance = Native::instance()?;
        let surface = loan.create(&instance)?;
        let gpu = Native::request(&instance, config.adapter, Some(&surface))?;
        let mut device = Self::from_native(config, gpu)?;
        let host = loan.host;
        let target = WgpuTarget {
            surface: Some(surface),
            lease: Box::new(loan),
            instance,
            id: device.identity(),
            configured: None,
            blit: None,
        };
        run(&mut device, &mut HostedTarget { target, host })
    }
}
