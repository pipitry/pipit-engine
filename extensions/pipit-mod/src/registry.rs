use super::*;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Phase {
    #[default]
    Discover,
    Construct,
    Register,
    Modify,
    Freeze,
    Runtime,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Highest,
    High,
    #[default]
    Normal,
    Low,
    Lowest,
}
type Patch<T> = (Priority, ResourceId, Box<dyn FnOnce(&mut T)>);
/// Stable insertion order breaks equal priorities; higher priority writes last.
pub struct Registry<T> {
    phase: Phase,
    entries: BTreeMap<ResourceId, T>,
    tags: BTreeMap<TagId, BTreeSet<ResourceId>>,
    pending: Vec<Patch<T>>,
}
impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self {
            phase: Phase::Discover,
            entries: BTreeMap::new(),
            tags: BTreeMap::new(),
            pending: Vec::new(),
        }
    }
}
impl Phase {
    pub(super) fn check(self, expected: Phase) -> Result<()> {
        if self != expected {
            return Err(ModError::Phase {
                expected,
                actual: self,
            });
        }
        Ok(())
    }

    pub(super) fn check_next(self, to: Phase) -> Result<()> {
        use Phase::*;
        self.check(match to {
            Construct => Discover,
            Register => Construct,
            Modify => Register,
            Freeze => Modify,
            Runtime => Freeze,
            Discover => return Err(invalid("cannot rewind")),
        })
    }
}
impl<T> Registry<T> {
    pub fn advance(&mut self, to: Phase) -> Result<()> {
        self.phase.check_next(to)?;
        if to == Phase::Freeze {
            self.pending.sort_by_key(|p| std::cmp::Reverse(p.0));
            for (_, id, apply) in self.pending.drain(..) {
                apply(
                    self.entries
                        .get_mut(&id)
                        .ok_or_else(|| invalid(id.as_str()))?,
                )
            }
        }
        self.phase = to;
        Ok(())
    }
    pub fn register(&mut self, owner: &str, id: ResourceId, value: T) -> Result<()> {
        self.phase.check(Phase::Register)?;
        if id.owner() != owner {
            return Err(invalid("foreign namespace"));
        }
        if self.entries.contains_key(&id) {
            return Err(ModError::Duplicate(id.as_str().into()));
        }
        self.entries.insert(id, value);
        Ok(())
    }
    pub fn tag(&mut self, tag: TagId, id: ResourceId) -> Result<()> {
        self.phase.check(Phase::Register)?;
        if !self.entries.contains_key(&id) {
            return Err(invalid(id.as_str()));
        }
        self.tags.entry(tag).or_default().insert(id);
        Ok(())
    }
    pub fn patch(
        &mut self,
        id: &ResourceId,
        priority: Priority,
        apply: impl FnOnce(&mut T) + 'static,
    ) -> Result<()> {
        self.phase.check(Phase::Modify)?;
        if !self.entries.contains_key(id) {
            return Err(invalid(id.as_str()));
        }
        self.pending.push((priority, id.clone(), Box::new(apply)));
        Ok(())
    }
    pub fn get(&self, id: &ResourceId) -> Option<&T> {
        self.entries.get(id)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&ResourceId, &T)> {
        self.entries.iter()
    }
    pub fn members(&self, tag: &TagId) -> impl Iterator<Item = &ResourceId> {
        self.tags.get(tag).into_iter().flatten()
    }
    pub fn tags<'a>(&'a self, id: &'a ResourceId) -> impl Iterator<Item = &'a TagId> {
        self.tags
            .iter()
            .filter_map(move |(k, v)| v.contains(id).then_some(k))
    }
}
#[derive(Default, Debug)]
pub struct FaultIsolator(BTreeMap<String, ModError>);
impl FaultIsolator {
    pub fn failures(&self) -> impl Iterator<Item = (&str, &ModError)> {
        self.0.iter().map(|(k, e)| (k.as_str(), e))
    }
    pub fn disabled(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }
    pub fn fault(&self, id: &str) -> Option<&ModError> {
        self.0.get(id)
    }
    pub fn disable(&mut self, id: &str, error: ModError) {
        self.0.entry(id.into()).or_insert(error);
    }
    pub fn run<T>(&mut self, id: &str, body: impl FnOnce() -> Result<T>) -> Option<T> {
        if self.disabled(id) {
            return None;
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body))
            .unwrap_or_else(|_| Err(invalid("callback panic")))
        {
            Ok(value) => Some(value),
            Err(e) => {
                self.disable(id, e);
                None
            }
        }
    }
}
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
#[derive(Default)]
pub struct EventBus<H>(Vec<(Priority, String, H)>);
impl<H> EventBus<H> {
    pub fn subscribe(&mut self, id: &str, priority: Priority, handler: H) {
        let index = self.0.partition_point(|p| p.0 <= priority);
        self.0.insert(index, (priority, id.into(), handler));
    }
    /// Mutations and cancellation are committed together, only on success.
    pub fn dispatch<T: Clone>(
        &self,
        event: &mut Event<T>,
        faults: &mut FaultIsolator,
        mut call: impl FnMut(&str, &H, &mut Event<T>) -> Result<()>,
    ) {
        for (_, id, handler) in &self.0 {
            if event.cancelled {
                break;
            }
            let mut trial = event.clone();
            if faults.run(id, || call(id, handler, &mut trial)).is_some() {
                *event = trial
            }
        }
    }
}
