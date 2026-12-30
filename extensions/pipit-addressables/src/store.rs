//! Typed asset storage. IDs are weak; removal is explicit and fails while pinned.
#![forbid(unsafe_code)]

mod dependencies;
pub use dependencies::{CycleDetected, DependencyGraph, LoadState};
use std::{
    collections::HashMap,
    fmt,
    hash::{Hash, Hasher},
    marker::PhantomData,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

/// Type-erased identity for dependency edges across stores. Not a lookup capability.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
pub struct AssetKey {
    pub store_id: u64,
    pub index: usize,
    pub generation: u64,
}

/// Copyable even when `T` cannot be cloned. Only the originating store issues IDs.
pub struct AssetId<T>(AssetKey, PhantomData<fn() -> T>);

impl<T> AssetId<T> {
    pub fn key(self) -> AssetKey {
        self.0
    }
}
impl<T> Copy for AssetId<T> {}
impl<T> Clone for AssetId<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> PartialEq for AssetId<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl<T> Eq for AssetId<T> {}
impl<T> Hash for AssetId<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}
impl<T> fmt::Debug for AssetId<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Pins an entry within a live store. Drop all clones before calling `remove`.
pub struct AssetHandle<T> {
    id: AssetId<T>,
    pin: Arc<()>,
}
impl<T> Clone for AssetHandle<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            pin: self.pin.clone(),
        }
    }
}
impl<T> AssetHandle<T> {
    pub fn id(&self) -> AssetId<T> {
        self.id
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum AssetEvent<T> {
    Added(AssetId<T>),
    Modified(AssetId<T>),
    Removed(AssetId<T>),
}

/// Last observed absolute revision; clearing retained history never rewinds readers.
pub struct AssetEventCursor<T> {
    store_id: u64,
    revision: u64,
    marker: PhantomData<fn() -> T>,
}

struct Entry<T> {
    id: AssetId<T>,
    value: T,
    pin: Arc<()>,
    revision: u64,
    address: Option<Arc<str>>,
    dependencies: Vec<String>,
}

pub struct AssetStore<T> {
    store_id: u64,
    revision: u64,
    slots: Vec<Option<Entry<T>>>,
    free: Vec<usize>,
    addresses: HashMap<Arc<str>, AssetId<T>>,
    events: Vec<AssetEvent<T>>,
}

impl<T> Default for AssetStore<T> {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let store_id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .expect("asset store identities exhausted");
        Self {
            store_id,
            revision: 0,
            slots: Vec::new(),
            free: Vec::new(),
            addresses: HashMap::new(),
            events: Vec::new(),
        }
    }
}

impl<T> AssetStore<T> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.slots.len() - self.free.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn asset_revision(&self, id: AssetId<T>) -> Option<u64> {
        Some(self.entry(id)?.revision)
    }

    fn next_revision(&self) -> u64 {
        self.revision
            .checked_add(1)
            .expect("asset revisions exhausted")
    }

    pub fn insert(&mut self, value: T) -> AssetId<T> {
        self.add(None, value, Vec::new())
    }

    /// A duplicate address returns the existing ID as an error without replacing its value.
    pub fn insert_with_address(
        &mut self,
        address: &str,
        value: T,
    ) -> Result<AssetId<T>, AssetId<T>> {
        if let Some(id) = self.by_address(address) {
            return Err(id);
        }
        Ok(self.add(Some(address), value, Vec::new()))
    }

    pub(super) fn add(
        &mut self,
        address: Option<&str>,
        value: T,
        dependencies: Vec<String>,
    ) -> AssetId<T> {
        let revision = self.next_revision();
        let index = self.free.pop().unwrap_or_else(|| {
            self.slots.push(None);
            self.slots.len() - 1
        });
        // Every change gets a fresh revision. The insertion revision doubles as
        // the generation, even if the previous occupant lived for many edits.
        let id = AssetId(
            AssetKey {
                store_id: self.store_id,
                index,
                generation: revision,
            },
            PhantomData,
        );
        let address = address.map(Arc::<str>::from);
        if let Some(name) = &address {
            self.addresses.insert(name.clone(), id);
        }
        self.slots[index] = Some(Entry {
            id,
            value,
            address,
            dependencies,
            revision,
            pin: Arc::new(()),
        });
        self.revision = revision;
        self.events.push(AssetEvent::Added(id));
        id
    }

    fn entry(&self, id: AssetId<T>) -> Option<&Entry<T>> {
        self.slots
            .get(id.0.index)?
            .as_ref()
            .filter(|entry| entry.id == id)
    }
    pub fn contains(&self, id: AssetId<T>) -> bool {
        self.entry(id).is_some()
    }
    pub fn get(&self, id: AssetId<T>) -> Option<&T> {
        Some(&self.entry(id)?.value)
    }
    pub fn by_address(&self, address: &str) -> Option<AssetId<T>> {
        self.addresses.get(address).copied()
    }
    pub fn dependencies(&self, id: AssetId<T>) -> Option<&[String]> {
        Some(&self.entry(id)?.dependencies)
    }

    pub fn handle(&self, id: AssetId<T>) -> Option<AssetHandle<T>> {
        Some(AssetHandle {
            id,
            pin: self.entry(id)?.pin.clone(),
        })
    }
    pub fn handle_count(&self, id: AssetId<T>) -> Option<usize> {
        Some(Arc::strong_count(&self.entry(id)?.pin) - 1)
    }

    /// Granting a mutable borrow counts as modification, even if not written through.
    pub fn get_mut(&mut self, id: AssetId<T>) -> Option<&mut T> {
        self.entry(id)?;
        self.revision = self.next_revision();
        let entry = self.slots[id.0.index].as_mut()?;
        entry.revision = self.revision;
        self.events.push(AssetEvent::Modified(id));
        Some(&mut entry.value)
    }

    pub fn remove(&mut self, id: AssetId<T>) -> Option<T> {
        if self.handle_count(id)? != 0 {
            return None;
        }
        self.revision = self.next_revision();
        let entry = self.slots[id.0.index].take()?;
        if let Some(name) = entry.address {
            self.addresses.remove(&name);
        }
        self.free.push(id.0.index);
        self.events.push(AssetEvent::Removed(id));
        Some(entry.value)
    }

    /// Start at the earliest retained event.
    pub fn cursor(&self) -> AssetEventCursor<T> {
        AssetEventCursor {
            store_id: self.store_id,
            revision: self.revision - self.events.len() as u64,
            marker: PhantomData,
        }
    }

    /// Reads all pending, retained events. A cursor for a different store is rejected.
    pub fn events(&self, cursor: &mut AssetEventCursor<T>) -> Option<&[AssetEvent<T>]> {
        if cursor.store_id != self.store_id {
            return None;
        }
        let unread = (self.revision - cursor.revision).min(self.events.len() as u64);
        cursor.revision = self.revision;
        Some(&self.events[self.events.len() - unread as usize..])
    }

    /// The host may discard history after all interested readers have consumed it.
    pub fn clear_events(&mut self) {
        self.events.clear();
    }
}
