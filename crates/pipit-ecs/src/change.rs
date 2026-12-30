use std::ops::{Deref, DerefMut};

/// Caller-driven change clock. Zero denotes the time before the first write.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Tick(pub u64);

/// Insertion and last mutable access for one component or resource.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChangeTicks {
    /// Initial insertion, not replacement.
    pub added: Tick,
    /// Last insertion, replacement or mutable dereference.
    pub changed: Tick,
}

pub(crate) struct Tracked<T> {
    pub value: T,
    pub ticks: ChangeTicks,
}

impl<T> Tracked<T> {
    pub fn new(value: T, now: Tick) -> Self {
        Self {
            value,
            ticks: ChangeTicks {
                added: now,
                changed: now,
            },
        }
    }

    pub fn borrow(&mut self, now: Tick) -> Mut<'_, T> {
        Mut { entry: self, now }
    }

    pub fn replace(&mut self, value: T, now: Tick) -> T {
        self.ticks.changed = now;
        std::mem::replace(&mut self.value, value)
    }
}

/// Exclusive access that records a change only on mutable dereference.
pub struct Mut<'a, T> {
    entry: &'a mut Tracked<T>,
    now: Tick,
}

impl<T> Deref for Mut<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.entry.value
    }
}

impl<T> DerefMut for Mut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.entry.ticks.changed = self.now;
        &mut self.entry.value
    }
}

impl<'a, T> Mut<'a, T> {
    pub(crate) fn into_untracked(self) -> &'a mut T {
        &mut self.entry.value
    }

    /// Assign and mark changed only if the new value differs.
    pub fn set_if_neq(&mut self, value: T) -> bool
    where
        T: PartialEq,
    {
        if self.entry.value == value {
            return false;
        }
        **self = value;
        true
    }

    /// Whether inserted strictly after `since`.
    pub fn is_added(&self, since: Tick) -> bool {
        self.entry.ticks.added > since
    }

    /// Whether changed strictly after `since`.
    pub fn is_changed(&self, since: Tick) -> bool {
        self.entry.ticks.changed > since
    }
}
