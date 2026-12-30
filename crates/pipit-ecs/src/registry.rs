//! Type lookup never dictates iteration order. Each slot pairs one concrete
//! storage with its monomorphized maintenance operation (or `()` for data).
use std::{
    any::{Any, TypeId},
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
};

// Only compiler-generated TypeIds enter this table. Preserve their hash word
// instead of running a keyed string hash for every component lookup. Equality
// still compares the complete TypeId; byte writes cover other std implementations.
#[derive(Default)]
struct TypeHash(u64);
impl Hasher for TypeHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write_u64(&mut self, word: u64) {
        self.0 = self.0.rotate_left(13) ^ word;
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.wrapping_mul(0x100000001b3) ^ u64::from(b);
        }
    }
}

pub(crate) struct Registry<M = ()> {
    indices: HashMap<TypeId, usize, BuildHasherDefault<TypeHash>>,
    slots: Vec<Slot<M>>,
}

pub(crate) struct Slot<M> {
    pub data: Box<dyn Any>,
    pub op: M,
}

impl<M> Default for Registry<M> {
    fn default() -> Self {
        Self {
            indices: HashMap::default(),
            slots: Vec::new(),
        }
    }
}

impl<M> Registry<M> {
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.slots[*self.indices.get(&TypeId::of::<T>())?]
            .data
            .downcast_ref()
    }

    pub fn get_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.slots[*self.indices.get(&TypeId::of::<T>())?]
            .data
            .downcast_mut()
    }

    pub fn ensure<T: Default + 'static>(&mut self, op: M) -> (usize, &mut T) {
        let index = *self.indices.entry(TypeId::of::<T>()).or_insert_with(|| {
            let index = self.slots.len();
            self.slots.push(Slot {
                data: Box::<T>::default(),
                op,
            });
            index
        });
        (
            index,
            self.slots[index]
                .data
                .downcast_mut()
                .expect("registered type"),
        )
    }

    pub fn slots(&mut self) -> &mut [Slot<M>] {
        &mut self.slots
    }

    // Callers check type overlap even when a type was never registered.
    pub fn distinct<const N: usize>(&mut self, types: [TypeId; N]) -> Option<[&mut dyn Any; N]> {
        let indices = types.map(|ty| self.indices.get(&ty).copied().unwrap_or(usize::MAX));
        let slots = self.slots.get_disjoint_mut(indices).ok()?;
        Some(slots.map(|slot| slot.data.as_mut()))
    }
}
