use crate::Bundle;
use std::{
    fmt,
    hash::{Hash, Hasher},
    marker::PhantomData,
    sync::atomic::{AtomicUsize, Ordering},
};

// Identity is only for rejecting foreign keys. It never participates in iteration.
static NEXT_TABLE: AtomicUsize = AtomicUsize::new(0);

fn claim_id(next: &AtomicUsize) -> Option<usize> {
    next.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
struct Key {
    owner: usize,
    slot: u32,
    generation: u32,
}

/// Copyable identity of a row in one particular [`Table`]. Not a dense index
/// or a persistent ID. Equality and hashing include the table instance.
pub struct Entity<B>(Key, PhantomData<fn(B) -> B>);

// The schema is invariant; none of the handle traits require component traits.
impl<B> Copy for Entity<B> {}
impl<B> Clone for Entity<B> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<B> PartialEq for Entity<B> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl<B> Eq for Entity<B> {}
impl<B> Hash for Entity<B> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}
impl<B> fmt::Debug for Entity<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<B> Entity<B> {
    /// Stable for the lifetime of the entity, reusable after removal.
    pub fn slot(self) -> u32 {
        self.0.slot
    }

    /// Starts at zero and increases on slot reuse. Never wraps.
    pub fn generation(self) -> u32 {
        self.0.generation
    }
}

struct Slot {
    generation: u32,
    location: Location,
}

enum Location {
    Row(u32),
    Free { next: Option<u32> },
    Retired,
}

/// Dense structure-of-arrays storage for one fixed [`Bundle`] schema.
///
/// Logical slots point to dense rows; the entity column is the reverse map.
/// Removing a row moves the last row into its place without changing that
/// entity's identity. Vacancies form an intrusive LIFO list.
pub struct Table<B: Bundle> {
    owner: usize,
    slots: Vec<Slot>,
    free: Option<u32>,
    retired: usize,
    entities: Vec<Entity<B>>,
    columns: B::Storage,
}

impl<B: Bundle> Default for Table<B> {
    fn default() -> Self {
        Self::new()
    }
}

impl<B: Bundle> Table<B> {
    /// Create an empty table. Panics rather than reusing a table identity if
    /// the process exhausts the `usize` identity counter.
    pub fn new() -> Self {
        Self {
            owner: claim_id(&NEXT_TABLE).expect("table identities exhausted"),
            slots: Vec::new(),
            free: None,
            retired: 0,
            entities: Vec::new(),
            columns: B::Storage::default(),
        }
    }

    /// Create an empty table preallocated for at least `capacity` rows.
    pub fn with_capacity(capacity: usize) -> Self {
        let mut table = Self::new();
        table.reserve(capacity);
        table
    }

    /// Number of live entities.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// Whether there are no live entities.
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Maximum live count before any vector must grow. Retiring a slot at
    /// generation `u32::MAX` can reduce this bound by one.
    pub fn capacity(&self) -> usize {
        let slots = self.slots.capacity().min(u32::MAX as usize) - self.retired;
        slots
            .min(self.entities.capacity())
            .min(B::capacity(&self.columns))
    }

    /// Reserve space for `additional` more live rows, counting reusable slots.
    /// Panics on exceeding `u32::MAX` total slots or vector size limits.
    pub fn reserve(&mut self, additional: usize) {
        let used = self.len() + self.retired;
        assert!(
            additional <= u32::MAX as usize - used,
            "slot limit exceeded"
        );
        self.slots
            .reserve((used + additional).saturating_sub(self.slots.len()));
        self.entities.reserve(additional);
        B::reserve(&mut self.columns, additional);
    }

    /// Append a row, reusing the most recently freed slot first. Grows as
    /// needed with the same limits as [`reserve`](Self::reserve).
    pub fn spawn(&mut self, row: B) -> Entity<B> {
        if self.len() == self.capacity() {
            self.reserve(1);
        }
        // All potentially failing capacity changes precede structural changes.
        let location = Location::Row(self.len() as u32);
        let slot = if let Some(index) = self.free {
            let slot = &mut self.slots[index as usize];
            let Location::Free { next } = slot.location else {
                unreachable!("free list must only contain vacant slots")
            };
            self.free = next;
            slot.location = location;
            index
        } else {
            let index = self.slots.len() as u32;
            self.slots.push(Slot {
                generation: 0,
                location,
            });
            index
        };
        let key = Key {
            owner: self.owner,
            slot,
            generation: self.slots[slot as usize].generation,
        };
        let entity = Entity(key, PhantomData);
        self.entities.push(entity);
        B::push(&mut self.columns, row);
        entity
    }

    fn resolve(&self, entity: Entity<B>) -> Option<usize> {
        let key = entity.0;
        if key.owner != self.owner {
            return None;
        }
        let slot = self.slots.get(key.slot as usize)?;
        match slot.location {
            Location::Row(row) if slot.generation == key.generation => Some(row as usize),
            _ => None,
        }
    }

    /// True only for a live entity issued by this table.
    pub fn contains(&self, entity: Entity<B>) -> bool {
        self.resolve(entity).is_some()
    }

    /// Borrow one live row. Foreign and expired handles return `None`.
    pub fn get(&self, entity: Entity<B>) -> Option<B::Ref<'_>> {
        Some(B::row(&self.columns, self.resolve(entity)?))
    }

    /// Exclusively borrow one live row. Foreign and expired handles return `None`.
    pub fn get_mut(&mut self, entity: Entity<B>) -> Option<B::Mut<'_>> {
        let index = self.resolve(entity)?;
        Some(B::row_mut(&mut self.columns, index))
    }

    /// Aligned entity and component slices, in current dense order.
    pub fn view(&self) -> (&[Entity<B>], B::Slices<'_>) {
        (&self.entities, B::slices(&self.columns))
    }

    /// Mutable component slices aligned with read-only identities. Structural
    /// mutation requires ending this borrow first.
    pub fn view_mut(&mut self) -> (&[Entity<B>], B::SlicesMut<'_>) {
        (&self.entities, B::slices_mut(&mut self.columns))
    }

    /// Swap-remove and return a live row. Foreign and expired handles have no
    /// effect. Reusable slots advance a generation; exhausted ones retire.
    pub fn despawn(&mut self, entity: Entity<B>) -> Option<B> {
        let index = self.resolve(entity)?;
        self.entities.swap_remove(index);
        if let Some(moved) = self.entities.get(index) {
            self.slots[moved.slot() as usize].location = Location::Row(index as u32);
        }

        let slot = &mut self.slots[entity.slot() as usize];
        if let Some(generation) = slot.generation.checked_add(1) {
            slot.generation = generation;
            slot.location = Location::Free { next: self.free };
            self.free = Some(entity.slot());
        } else {
            slot.location = Location::Retired;
            self.retired += 1;
        }
        Some(B::swap_remove(&mut self.columns, index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausted_table_ids_never_wrap() {
        let counter = AtomicUsize::new(usize::MAX - 1);
        assert_eq!(claim_id(&counter), Some(usize::MAX - 1));
        assert_eq!(claim_id(&counter), None);
        assert_eq!(claim_id(&counter), None);
    }

    #[test]
    fn last_generation_retires_without_resurrecting_old_keys() {
        let mut table = Table::with_capacity(4);
        let original = table.spawn((1,));
        let spare = table.spawn((2,));
        let survivor = table.spawn((3,));

        // Jump to the penultimate generation; all subsequent transitions use
        // the real free list, lookup and swap-removal paths.
        table.slots[0].generation = u32::MAX - 1;
        table.entities[0].0.generation = u32::MAX - 1;
        let penultimate = table.entities[0];
        assert_eq!(table.despawn(spare), Some((2,)));
        assert_eq!(table.despawn(penultimate), Some((1,)));
        let last = table.spawn((4,));
        assert_eq!((last.slot(), last.generation()), (0, u32::MAX));
        assert_eq!(table.despawn(last), Some((4,)));

        assert_eq!(table.spawn((5,)).slot(), spare.slot());
        assert_eq!(table.spawn((6,)).slot(), 3);
        table.reserve(2);
        assert!(table.capacity() >= table.len() + 2);
        for old in [original, penultimate, last] {
            assert!(!table.contains(old));
            assert!(table.despawn(old).is_none());
        }
        assert_eq!(table.get(survivor), Some((&3,)));
    }

    #[test]
    fn impossible_reservation_fails_before_changing_rows() {
        let mut table = Table::new();
        let id = table.spawn((9,));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            table.reserve(usize::MAX);
        }));
        assert!(result.is_err());
        assert_eq!(table.despawn(id), Some((9,)));
    }
}
