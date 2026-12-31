use super::{BTreeMap, FaultIsolator, ModProfiler, Priority, Result, invalid};

#[derive(Clone, Debug)]
pub struct Event<T> {
    pub payload: T,
    cancelled: bool,
}
impl<T> Event<T> {
    pub fn new(payload: T) -> Self {
        Self {
            payload,
            cancelled: false,
        }
    }
    pub fn cancel(&mut self) {
        self.cancelled = true
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled
    }
}

pub struct EventBus<H>(Vec<(Priority, String, H)>);
impl<H> Default for EventBus<H> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<H> EventBus<H> {
    pub fn subscribe(&mut self, id: &str, priority: Priority, handler: H) {
        let index = self.0.partition_point(|p| p.0 <= priority);
        self.0.insert(index, (priority, id.into(), handler));
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Dispatch order: highest first, then registration order for ties.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (Priority, &str, &H)> {
        self.0.iter().map(|(p, id, h)| (*p, id.as_str(), h))
    }
    pub fn has_active(&self, faults: &FaultIsolator) -> bool {
        self.iter().any(|(_, id, _)| !faults.disabled(id))
    }
    pub fn active_len(&self, faults: &FaultIsolator) -> usize {
        self.iter()
            .filter(|(_, id, _)| !faults.disabled(id))
            .count()
    }

    /// Mutations and cancellation are committed together, only on success.
    pub fn dispatch<T: Clone>(
        &self,
        event: &mut Event<T>,
        faults: &mut FaultIsolator,
        mut call: impl FnMut(&str, &H, &mut Event<T>) -> Result<()>,
    ) {
        for (_, id, handler) in self.iter() {
            if event.cancelled {
                break;
            }
            if faults.disabled(id) {
                continue;
            }
            // Cloning belongs to the host, not the subscriber's fault boundary.
            let mut trial = event.clone();
            if faults.run(id, || call(id, handler, &mut trial)).is_some() {
                *event = trial;
            }
        }
    }

    /// Returns None without constructing the event if no subscriber is active.
    /// Some contains the final event even if every callback failed; inspect
    /// [FaultIsolator::failures] for faults.
    pub fn dispatch_lazy<T: Clone>(
        &self,
        faults: &mut FaultIsolator,
        make_event: impl FnOnce() -> T,
        call: impl FnMut(&str, &H, &mut Event<T>) -> Result<()>,
    ) -> Option<Event<T>> {
        if !self.has_active(faults) {
            return None;
        }
        let mut event = Event::new(make_event());
        self.dispatch(&mut event, faults, call);
        Some(event)
    }

    /// Counts successful callbacks; observers share the same borrowed payload.
    pub fn dispatch_readonly<T: ?Sized>(
        &self,
        event: &T,
        faults: &mut FaultIsolator,
        mut call: impl FnMut(&str, &H, &T) -> Result<()>,
    ) -> usize {
        let mut successes = 0;
        for (_, id, handler) in self.iter() {
            if faults.run(id, || call(id, handler, event)).is_some() {
                successes += 1;
            }
        }
        successes
    }

    /// Constructs once only for active observers. Returns successful calls;
    /// zero can also mean all failed. Inspect [FaultIsolator::failures].
    pub fn dispatch_readonly_lazy<T>(
        &self,
        faults: &mut FaultIsolator,
        make_event: impl FnOnce() -> T,
        call: impl FnMut(&str, &H, &T) -> Result<()>,
    ) -> usize {
        if !self.has_active(faults) {
            return 0;
        }
        self.dispatch_readonly(&make_event(), faults, call)
    }

    pub fn dispatch_profiled<T: Clone>(
        &self,
        topic: &str,
        event: &mut Event<T>,
        faults: &mut FaultIsolator,
        profiler: &mut ModProfiler,
        mut call: impl FnMut(&str, &H, &mut Event<T>) -> Result<()>,
    ) {
        self.dispatch(event, faults, |id, h, trial| {
            profiler.measure(id, topic, 0, || call(id, h, trial))
        });
    }

    pub fn dispatch_readonly_profiled<T: ?Sized>(
        &self,
        topic: &str,
        event: &T,
        faults: &mut FaultIsolator,
        profiler: &mut ModProfiler,
        mut call: impl FnMut(&str, &H, &T) -> Result<()>,
    ) -> usize {
        self.dispatch_readonly(event, faults, |id, h, payload| {
            profiler.measure(id, topic, 0, || call(id, h, payload))
        })
    }
}

pub const MAX_TOPIC_BYTES: usize = 192;

/// Host-owned index. Registration accepts nonblank UTF-8 topics up to MAX_TOPIC_BYTES.
/// Unknown topics have no listeners and dispatch as an empty bus.
/// The host must authenticate the owner and check [crate::Capability::Events]
/// before registration. Use [Self::try_subscribe] for a shared listener limit.
pub struct EventHub<H> {
    topics: BTreeMap<String, EventBus<H>>,
    subscriptions: usize,
}

impl<H> Default for EventHub<H> {
    fn default() -> Self {
        Self {
            topics: BTreeMap::new(),
            subscriptions: 0,
        }
    }
}

impl<H> EventHub<H> {
    /// Register without a host quota. Counts towards subsequent limited registrations.
    pub fn subscribe(
        &mut self,
        topic: &str,
        owner: &str,
        priority: Priority,
        handler: H,
    ) -> Result<()> {
        self.try_subscribe(topic, owner, priority, handler, usize::MAX)
    }
    /// Reject before creating a topic if the total across all topics (including
    /// disabled and duplicate subscriptions) would exceed the host's limit.
    pub fn try_subscribe(
        &mut self,
        topic: &str,
        owner: &str,
        priority: Priority,
        handler: H,
        limit: usize,
    ) -> Result<()> {
        if self.subscriptions >= limit {
            return Err(super::ModError::Quota);
        }
        if topic.len() > MAX_TOPIC_BYTES || topic.trim().is_empty() {
            return Err(invalid("event topic"));
        }
        self.topics
            .entry(topic.into())
            .or_default()
            .subscribe(owner, priority, handler);
        self.subscriptions += 1;
        Ok(())
    }
    pub fn bus(&self, topic: &str) -> Option<&EventBus<H>> {
        self.topics.get(topic)
    }
    pub fn topics(&self) -> impl ExactSizeIterator<Item = &str> {
        self.topics.keys().map(String::as_str)
    }
    pub fn has_active(&self, topic: &str, faults: &FaultIsolator) -> bool {
        self.bus(topic).is_some_and(|bus| bus.has_active(faults))
    }
    pub fn active_len(&self, topic: &str, faults: &FaultIsolator) -> usize {
        self.bus(topic).map_or(0, |bus| bus.active_len(faults))
    }
    pub fn dispatch<T: Clone>(
        &self,
        topic: &str,
        event: &mut Event<T>,
        faults: &mut FaultIsolator,
        call: impl FnMut(&str, &H, &mut Event<T>) -> Result<()>,
    ) {
        if let Some(bus) = self.bus(topic) {
            bus.dispatch(event, faults, call);
        }
    }
    /// None for unknown or inactive topics. Otherwise returns the final event,
    /// not a success flag; inspect [FaultIsolator::failures] for callback errors.
    pub fn dispatch_lazy<T: Clone>(
        &self,
        topic: &str,
        faults: &mut FaultIsolator,
        make_event: impl FnOnce() -> T,
        call: impl FnMut(&str, &H, &mut Event<T>) -> Result<()>,
    ) -> Option<Event<T>> {
        self.bus(topic)?.dispatch_lazy(faults, make_event, call)
    }
    pub fn dispatch_readonly<T: ?Sized>(
        &self,
        topic: &str,
        event: &T,
        faults: &mut FaultIsolator,
        call: impl FnMut(&str, &H, &T) -> Result<()>,
    ) -> usize {
        self.bus(topic)
            .map_or(0, |bus| bus.dispatch_readonly(event, faults, call))
    }
    /// Returns successful calls. Skips construction for unknown or inactive
    /// topics; check [FaultIsolator::failures] to distinguish callback errors.
    pub fn dispatch_readonly_lazy<T>(
        &self,
        topic: &str,
        faults: &mut FaultIsolator,
        make_event: impl FnOnce() -> T,
        call: impl FnMut(&str, &H, &T) -> Result<()>,
    ) -> usize {
        self.bus(topic).map_or(0, |bus| {
            bus.dispatch_readonly_lazy(faults, make_event, call)
        })
    }
    pub fn dispatch_profiled<T: Clone>(
        &self,
        topic: &str,
        event: &mut Event<T>,
        faults: &mut FaultIsolator,
        profiler: &mut ModProfiler,
        call: impl FnMut(&str, &H, &mut Event<T>) -> Result<()>,
    ) {
        if let Some(bus) = self.bus(topic) {
            bus.dispatch_profiled(topic, event, faults, profiler, call);
        }
    }
    pub fn dispatch_readonly_profiled<T: ?Sized>(
        &self,
        topic: &str,
        event: &T,
        faults: &mut FaultIsolator,
        profiler: &mut ModProfiler,
        call: impl FnMut(&str, &H, &T) -> Result<()>,
    ) -> usize {
        self.bus(topic).map_or(0, |bus| {
            bus.dispatch_readonly_profiled(topic, event, faults, profiler, call)
        })
    }
}
