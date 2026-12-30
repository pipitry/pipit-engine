use crate::{ChangeTicks, EntityId, Mut, Tick, WorldError, change::Tracked};
use std::marker::PhantomData;

/// Ordered removal log for a single component type, retained until rotation.
pub struct Removed<T> {
    ids: Vec<EntityId>,
    marker: PhantomData<fn(T) -> T>,
}

impl<T> Removed<T> {
    /// Removed identities, including their original generations.
    pub fn as_slice(&self) -> &[EntityId] {
        &self.ids
    }
}

type Hook<T> = Box<dyn FnMut(EntityId, &T)>;

/// Sparse slot-to-row index with swap removal and deterministic dense order.
/// Standalone users manage liveness and ticks; [`crate::World`] does both.
pub struct SparseSet<T> {
    sparse: Vec<usize>,
    dense: Vec<(EntityId, Tracked<T>)>,
    removed: Removed<T>,
    pub(crate) insert_hooks: Vec<Hook<T>>,
    pub(crate) remove_hooks: Vec<Hook<T>>,
}

impl<T> Default for SparseSet<T> {
    fn default() -> Self {
        Self {
            sparse: Vec::new(),
            dense: Vec::new(),
            removed: Removed {
                ids: Vec::new(),
                marker: PhantomData,
            },
            insert_hooks: Vec::new(),
            remove_hooks: Vec::new(),
        }
    }
}

impl<T> SparseSet<T> {
    /// An empty column without preallocated storage.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of attached components.
    pub fn len(&self) -> usize {
        self.dense.len()
    }

    /// Whether the column is empty.
    pub fn is_empty(&self) -> bool {
        self.dense.is_empty()
    }

    fn index(&self, id: EntityId) -> Option<usize> {
        let row = *self.sparse.get(id.slot() as usize)?;
        (self.dense.get(row)?.0 == id).then_some(row)
    }

    /// Check the entire identity, not just the slot.
    pub fn contains(&self, id: EntityId) -> bool {
        self.index(id).is_some()
    }

    /// Borrow a component without recording a change.
    pub fn get(&self, id: EntityId) -> Option<&T> {
        Some(&self.dense[self.index(id)?].1.value)
    }

    /// Get a change-tracked exclusive borrow.
    pub fn get_mut(&mut self, id: EntityId, now: Tick) -> Option<Mut<'_, T>> {
        let row = self.index(id)?;
        Some(self.dense[row].1.borrow(now))
    }

    /// Read the insertion and last change ticks.
    pub fn ticks(&self, id: EntityId) -> Option<ChangeTicks> {
        Some(self.dense[self.index(id)?].1.ticks)
    }

    /// Append or replace. A different identity in the same slot must be
    /// removed first, even if its generation is older.
    pub fn insert(&mut self, id: EntityId, value: T, now: Tick) -> Result<Option<T>, WorldError> {
        let slot = id.slot() as usize;
        if slot >= self.sparse.len() {
            self.sparse.resize(slot + 1, usize::MAX);
        }
        let row = &mut self.sparse[slot];
        let previous = if let Some((key, entry)) = self.dense.get_mut(*row) {
            if *key != id {
                return Err(WorldError::OccupiedSlot(*key));
            }
            Some(entry.replace(value, now))
        } else {
            *row = self.dense.len();
            self.dense.push((id, Tracked::new(value, now)));
            None
        };
        for hook in &mut self.insert_hooks {
            hook(id, &self.dense[*row].1.value);
        }
        Ok(previous)
    }

    /// Detach, repair the moved row's index, log, then notify observers.
    pub fn remove(&mut self, id: EntityId) -> Option<T> {
        let row = self.index(id)?;
        let (_, entry) = self.dense.swap_remove(row);
        self.sparse[id.slot() as usize] = usize::MAX;
        if let Some((moved, _)) = self.dense.get(row) {
            self.sparse[moved.slot() as usize] = row;
        }
        self.removed.ids.push(id);
        for hook in &mut self.remove_hooks {
            hook(id, &entry.value);
        }
        Some(entry.value)
    }

    /// All successful removals since the last clear.
    pub fn removed(&self) -> &Removed<T> {
        &self.removed
    }

    /// End the removal frame, retaining log capacity.
    pub fn clear_removed(&mut self) {
        self.removed.ids.clear();
    }

    /// Iterate in current dense order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (EntityId, &T)> {
        self.dense.iter().map(|(id, entry)| (*id, &entry.value))
    }

    /// Traverse exclusively; visiting alone does not dirty any value.
    pub fn iter_mut(&mut self, now: Tick) -> impl ExactSizeIterator<Item = (EntityId, Mut<'_, T>)> {
        self.dense
            .iter_mut()
            .map(move |(id, entry)| (*id, entry.borrow(now)))
    }
}
