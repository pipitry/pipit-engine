//! Private storage shared by the scene graph and backend resource tables.
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Key {
    owner: u64,
    index: usize,
    generation: u64,
}

struct Slot<T> {
    key: Key,
    value: Option<T>,
}

pub(super) struct Arena<T> {
    owner: u64,
    slots: Vec<Slot<T>>,
    vacancies: Vec<usize>,
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self::with_capacity(0)
    }
}

impl<T> Arena<T> {
    pub fn with_capacity(capacity: usize) -> Self {
        static OWNER: AtomicU64 = AtomicU64::new(1);
        let owner = OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |i| i.checked_add(1))
            .expect("arena identities exhausted");
        Self {
            owner,
            slots: Vec::with_capacity(capacity),
            vacancies: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len() - self.vacancies.len()
    }

    pub fn insert(&mut self, value: T) -> Key {
        if let Some(index) = self.vacancies.pop() {
            let slot = &mut self.slots[index];
            slot.value = Some(value);
            return slot.key;
        }
        let key = Key {
            owner: self.owner,
            index: self.slots.len(),
            generation: 1,
        };
        self.slots.push(Slot {
            key,
            value: Some(value),
        });
        key
    }

    pub fn get(&self, key: Key) -> Option<&T> {
        self.slots
            .get(key.index)
            .filter(|s| s.key == key)?
            .value
            .as_ref()
    }
    pub fn get_mut(&mut self, key: Key) -> Option<&mut T> {
        self.slots
            .get_mut(key.index)
            .filter(|s| s.key == key)?
            .value
            .as_mut()
    }
    pub fn remove(&mut self, key: Key) -> Option<T> {
        let slot = self.slots.get_mut(key.index).filter(|s| s.key == key)?;
        slot.key.generation = key
            .generation
            .checked_add(1)
            .expect("slot generation exhausted");
        self.vacancies.push(key.index);
        slot.value.take()
    }
    pub fn iter(&self) -> impl Iterator<Item = (Key, &T)> {
        self.slots
            .iter()
            .filter_map(|s| Some((s.key, s.value.as_ref()?)))
    }
}
