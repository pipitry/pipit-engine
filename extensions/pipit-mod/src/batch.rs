//! Explicit opt-in observation only: no mutable or cancellable event coalescing.
use super::{EventBus, FaultIsolator, ModError, ModProfiler, Priority, Result, invalid};

pub const MAX_BATCH_ITEMS: usize = 4096;
#[derive(Clone, Copy, Debug)]
pub struct BatchConfig {
    pub max_items: usize,
}
impl Default for BatchConfig {
    fn default() -> Self {
        Self { max_items: 1024 }
    }
}

/// One queue and its observers. Subscriptions and fault state at flush time
/// apply to the entire queue. The host remains responsible for per-item size.
/// Authenticate the owner and check [crate::Capability::Events] before
/// registration. The item limit does not constrain subscriptions.
pub struct BatchEventBus<T, H> {
    config: BatchConfig,
    observers: EventBus<H>,
    items: Vec<T>,
}
impl<T, H> Default for BatchEventBus<T, H> {
    fn default() -> Self {
        Self {
            config: BatchConfig::default(),
            observers: EventBus::default(),
            items: Vec::new(),
        }
    }
}
impl<T, H> BatchEventBus<T, H> {
    pub fn new(config: BatchConfig) -> Result<Self> {
        if !(1..=MAX_BATCH_ITEMS).contains(&config.max_items) {
            return Err(ModError::Quota);
        }
        Ok(Self {
            config,
            ..Self::default()
        })
    }
    /// Register without a host quota. Counts towards [Self::try_subscribe].
    pub fn subscribe(&mut self, owner: &str, priority: Priority, handler: H) {
        self.observers.subscribe(owner, priority, handler);
    }
    /// Limit the total number of observers, including duplicates and disabled owners.
    pub fn try_subscribe(
        &mut self,
        owner: &str,
        priority: Priority,
        handler: H,
        limit: usize,
    ) -> Result<()> {
        if self.observers.len() >= limit {
            return Err(ModError::Quota);
        }
        self.subscribe(owner, priority, handler);
        Ok(())
    }
    pub fn observers(&self) -> &EventBus<H> {
        &self.observers
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn capacity(&self) -> usize {
        self.items.capacity()
    }
    pub fn clear(&mut self) {
        self.items.clear();
    }
    pub fn shrink_to(&mut self, min_capacity: usize) {
        self.items.shrink_to(min_capacity);
    }

    pub fn push_if_active(
        &mut self,
        faults: &FaultIsolator,
        make_item: impl FnOnce() -> T,
    ) -> Result<bool> {
        if !self.observers.has_active(faults) {
            return Ok(false);
        }
        if self.items.len() >= self.config.max_items {
            return Err(ModError::Quota);
        }
        self.items.push(make_item());
        Ok(true)
    }

    /// Returns successful observer calls and retains queue storage for reuse.
    pub fn flush(
        &mut self,
        faults: &mut FaultIsolator,
        call: impl FnMut(&str, &H, &[T]) -> Result<()>,
    ) -> usize {
        if self.is_empty() {
            return 0;
        }
        let successes = self
            .observers
            .dispatch_readonly(self.items.as_slice(), faults, call);
        self.clear();
        successes
    }

    /// Chunks in insertion order, each in listener priority order. Returns
    /// successful calls across all chunks, saturating at usize::MAX. A zero
    /// chunk size is rejected without draining.
    pub fn flush_chunked(
        &mut self,
        chunk_size: usize,
        faults: &mut FaultIsolator,
        mut call: impl FnMut(&str, &H, &[T]) -> Result<()>,
    ) -> Result<usize> {
        if chunk_size == 0 {
            return Err(invalid("zero chunk size"));
        }
        let mut successes = 0usize;
        for chunk in self.items.chunks(chunk_size) {
            if !self.observers.has_active(faults) {
                break;
            }
            successes = successes
                .saturating_add(self.observers.dispatch_readonly(chunk, faults, &mut call));
        }
        self.clear();
        Ok(successes)
    }

    pub fn flush_profiled(
        &mut self,
        topic: &str,
        faults: &mut FaultIsolator,
        profiler: &mut ModProfiler,
        mut call: impl FnMut(&str, &H, &[T]) -> Result<()>,
    ) -> usize {
        self.flush(faults, |id, h, items| {
            profiler.measure(id, topic, items.len(), || call(id, h, items))
        })
    }
}
