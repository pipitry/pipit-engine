use std::{
    error::Error,
    fmt,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Opaque cross-component identity. Only an allocator can mint an ID.
/// Ordering within one allocator matches [`Self::to_bits`].
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct EntityId {
    generation: u32,
    slot: u32,
    owner: usize,
}

impl EntityId {
    /// Reusable slot, not a dense index.
    pub fn slot(self) -> u32 {
        self.slot
    }

    /// Zero initially; increases on every reuse of this slot.
    pub fn generation(self) -> u32 {
        self.generation
    }

    /// Deterministic tie-break key within a world. Excludes process-local
    /// allocator identity, so it cannot be converted back into a handle.
    pub fn to_bits(self) -> u64 {
        (u64::from(self.generation) << 32) | u64::from(self.slot)
    }
}

/// A failed allocation never recycles a previously issued identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntityError {
    /// No reusable slot and the slot limit has been reached.
    SlotsExhausted,
    /// This free slot was retired. A subsequent request may use another slot.
    GenerationExhausted,
}

impl fmt::Display for EntityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SlotsExhausted => "entity slots exhausted",
            Self::GenerationExhausted => "entity generation exhausted; slot retired",
        })
    }
}

impl Error for EntityError {}

struct Slot {
    generation: u32,
    state: State,
}

#[derive(PartialEq)]
enum State {
    Reserved,
    Alive,
    Vacant,
}

/// Single-owner generational allocator with LIFO reuse and explicit reservation.
pub struct Entities {
    owner: usize,
    limit: u32,
    slots: Vec<Slot>,
    free: Vec<u32>,
    pending: Vec<u32>,
    live: usize,
}

impl Default for Entities {
    fn default() -> Self {
        Self::new()
    }
}

impl Entities {
    /// Create an empty allocator. Panics on process identity exhaustion.
    pub fn new() -> Self {
        Self::with_slot_limit(u32::MAX)
    }

    /// Limit total slots including retired ones, without preallocating memory.
    pub fn with_slot_limit(limit: u32) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let owner = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .expect("allocator identities exhausted");
        Self {
            owner,
            limit,
            slots: Vec::new(),
            free: Vec::new(),
            pending: Vec::new(),
            live: 0,
        }
    }

    fn allocate(&mut self, state: State) -> Result<EntityId, EntityError> {
        let slot = if let Some(index) = self.free.pop() {
            let entry = &mut self.slots[index as usize];
            // Failure leaves a vacant slot permanently out of the free list.
            entry.generation = entry
                .generation
                .checked_add(1)
                .ok_or(EntityError::GenerationExhausted)?;
            entry.state = state;
            index
        } else {
            let index = self.slots.len() as u32;
            if index == self.limit {
                return Err(EntityError::SlotsExhausted);
            }
            self.slots.push(Slot {
                generation: 0,
                state,
            });
            index
        };
        Ok(self.id(slot))
    }

    fn id(&self, slot: u32) -> EntityId {
        EntityId {
            generation: self.slots[slot as usize].generation,
            slot,
            owner: self.owner,
        }
    }

    /// Allocate one live identity without flushing any reservations.
    pub fn spawn(&mut self) -> Result<EntityId, EntityError> {
        let id = self.allocate(State::Alive)?;
        self.live += 1;
        Ok(id)
    }

    /// Claim an identity that is not live until [`Self::flush_reserved`].
    pub fn reserve(&mut self) -> Result<EntityId, EntityError> {
        let id = self.allocate(State::Reserved)?;
        self.pending.push(id.slot);
        Ok(id)
    }

    /// Activate all outstanding reservations, in reservation order.
    pub fn flush_reserved(&mut self) {
        self.live += self.pending.len();
        for index in self.pending.drain(..) {
            self.slots[index as usize].state = State::Alive;
        }
    }

    /// Free a live identity. Foreign, reserved and stale identities do nothing.
    pub fn despawn(&mut self, id: EntityId) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        self.slots[id.slot as usize].state = State::Vacant;
        self.free.push(id.slot);
        self.live -= 1;
        true
    }

    /// Check allocator identity, generation and liveness.
    pub fn is_alive(&self, id: EntityId) -> bool {
        id.owner == self.owner
            && self.slots.get(id.slot as usize).is_some_and(|entry| {
                entry.state == State::Alive && entry.generation == id.generation
            })
    }

    /// Number of live identities, excluding reservations.
    pub fn len(&self) -> usize {
        self.live
    }

    /// Whether no identity is live.
    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// Iterate live identities by increasing slot, irrespective of reuse order.
    pub fn iter_alive(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.iter_alive_from(0)
    }

    pub(crate) fn iter_alive_from(&self, start: usize) -> impl Iterator<Item = EntityId> + '_ {
        self.slots
            .iter()
            .enumerate()
            .skip(start)
            .filter(|(_, entry)| entry.state == State::Alive)
            .map(|(i, _)| self.id(i as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_generation_is_reported_and_retired() {
        let mut ids = Entities::with_slot_limit(2);
        let first = ids.spawn().unwrap();
        assert!(ids.despawn(first));
        ids.slots[0].generation = u32::MAX - 1;
        let last = ids.reserve().unwrap();
        ids.flush_reserved();
        assert_eq!(last.generation(), u32::MAX);
        assert!(ids.despawn(last));
        assert_eq!(ids.spawn(), Err(EntityError::GenerationExhausted));
        assert_eq!(ids.spawn().unwrap().slot(), 1);
        assert_eq!(ids.reserve(), Err(EntityError::SlotsExhausted));
        assert!(!ids.is_alive(first) && !ids.is_alive(last));
        assert_eq!(ids.len(), 1);
    }
}
