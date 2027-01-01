use super::*;
use pollster::block_on;
#[cfg(test)]
mod faults;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
pub(crate) fn driver(operation: &'static str, e: impl std::fmt::Display) -> Error {
    Error::Driver {
        operation,
        detail: e.to_string(),
    }
}

pub(crate) struct Native {
    pub device: w::Device,
    pub queue: w::Queue,
    pub adapter: w::Adapter,
    pub limits: w::Limits,
    pub name: String,
    #[cfg(test)]
    pub buffer_creations: std::cell::Cell<usize>,
    lost: Arc<AtomicBool>,
    uncaptured: Arc<AtomicBool>,
}
impl Native {
    pub fn open(policy: AdapterPolicy) -> Result<Self, Error> {
        Self::request(&Self::instance()?, policy, None)
    }
    pub fn instance() -> Result<w::Instance, Error> {
        let backends = w::Instance::enabled_backend_features()
            & (w::Backends::VULKAN | w::Backends::METAL | w::Backends::DX12);
        if backends.is_empty() {
            return Err(Error::Graphics("no compiled native GPU backend"));
        }
        Ok(w::Instance::new(w::InstanceDescriptor {
            backends,
            ..w::InstanceDescriptor::new_without_display_handle()
        }))
    }
    pub fn request(
        instance: &w::Instance,
        policy: AdapterPolicy,
        compatible_surface: Option<&w::Surface<'_>>,
    ) -> Result<Self, Error> {
        let adapter = block_on(instance.request_adapter(&w::RequestAdapterOptions {
            compatible_surface,
            power_preference: match policy {
                AdapterPolicy::HighPerformance => w::PowerPreference::HighPerformance,
                AdapterPolicy::LowPower => w::PowerPreference::LowPower,
                _ => Default::default(),
            },
            force_fallback_adapter: policy == AdapterPolicy::Software,
            ..Default::default()
        }))
        .map_err(|e| driver("select adapter", e))?;
        let features = adapter.features()
            & (w::Features::TEXTURE_COMPRESSION_BC
                | w::Features::TEXTURE_COMPRESSION_ASTC
                | w::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
        let (device, queue) = block_on(adapter.request_device(&w::DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| driver("open device", e))?;
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Release));
        let uncaptured = Arc::new(AtomicBool::new(false));
        let flag = uncaptured.clone();
        device.on_uncaptured_error(Arc::new(move |_| flag.store(true, Ordering::Release)));
        let name = format!("{:?}", adapter.get_info().backend).to_ascii_lowercase();
        let limits = device.limits();
        Ok(Self {
            device,
            queue,
            adapter,
            limits,
            name,
            #[cfg(test)]
            buffer_creations: Default::default(),
            lost,
            uncaptured,
        })
    }
    pub fn live(&self) -> Result<(), Error> {
        if self.lost.load(Ordering::Acquire) {
            return Err(driver("device lost", "create a new session"));
        }
        Ok(())
    }
    pub fn check(&self) -> Result<(), Error> {
        self.live()?;
        if self.uncaptured.load(Ordering::Acquire) {
            Err(Error::RecoveryRequired)
        } else {
            Ok(())
        }
    }
    pub fn recover(&self) -> Result<(), Error> {
        self.live()?;
        self.uncaptured.store(false, Ordering::Release);
        if let Err(e) = self.poll(w::PollType::wait_indefinitely()) {
            self.uncaptured.store(true, Ordering::Release);
            return Err(e);
        }
        Ok(())
    }
    // Once the queue returned an index we must track even ambiguous work,
    // unless loss made the entire session unusable. A failed submission
    // without an index never gets here and can still roll back normally.
    pub fn track_submission(
        &self,
        outcome: Result<(), Error>,
        done: impl FnOnce() + Send + 'static,
    ) -> Result<(), Error> {
        self.live()?;
        self.queue.on_submitted_work_done(done);
        self.live()?;
        outcome.map_err(|_| Error::RecoveryRequired)
    }
    pub fn poll(&self, how: w::PollType) -> Result<(), Error> {
        self.guarded_poll(|| self.device.poll(how).map(|_| ()))
    }
    fn guarded_poll(&self, poll: impl FnOnce() -> Result<(), w::PollError>) -> Result<(), Error> {
        self.check()?;
        // wgpu 31 routes non-PollError failures (including loss) through
        // handle_error_fatal. Never reuse a device after unwinding through it.
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(poll)).map_err(|_| {
                self.lost.store(true, Ordering::Release);
                driver("poll", "fatal device failure; create a new session")
            })?;
        self.check()?;
        result.map_err(|e| driver("poll", e))
    }
    pub fn scoped<T>(&self, operation: &'static str, f: impl FnOnce() -> T) -> Result<T, Error> {
        self.check()?;
        let oom = self.device.push_error_scope(w::ErrorFilter::OutOfMemory);
        let internal = self.device.push_error_scope(w::ErrorFilter::Internal);
        let validation = self.device.push_error_scope(w::ErrorFilter::Validation);
        let value = f();
        let error = block_on(validation.pop())
            .or(block_on(internal.pop()))
            .or(block_on(oom.pop()));
        self.check()?;
        match error {
            None => Ok(value),
            Some(e) => Err(driver(operation, e)),
        }
    }
    pub fn buffer(
        &self,
        size: u64,
        usage: w::BufferUsages,
        mapped: bool,
    ) -> Result<w::Buffer, Error> {
        if size == 0 || size > self.limits.max_buffer_size {
            return Err(Error::InvalidLimits);
        }
        self.scoped("create buffer", || {
            #[cfg(test)]
            self.buffer_creations.set(self.buffer_creations.get() + 1);
            self.device.create_buffer(&w::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: mapped,
            })
        })
    }
}
