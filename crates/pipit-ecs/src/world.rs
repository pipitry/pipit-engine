use crate::{
    ChangeTicks, Entities, EntityError, EntityId, Mut, SparseSet, Tick, registry::Registry,
    resources::Binding,
};
use std::{any::Any, cell::RefCell, error::Error, fmt, rc::Rc};

/// Rejected component attachment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorldError {
    /// The handle is stale, foreign, or not flushed yet.
    NotAlive(EntityId),
    /// A standalone sparse set still holds this other identity in the slot.
    OccupiedSlot(EntityId),
}

impl fmt::Display for WorldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAlive(id) => write!(f, "entity is not live: {id:?}"),
            Self::OccupiedSlot(id) => write!(f, "slot still occupied by {id:?}"),
        }
    }
}

impl Error for WorldError {}

#[derive(Clone, Copy)]
pub(crate) enum Maintenance {
    Detach(EntityId),
    ClearLog,
}

type ColumnOp = fn(&mut dyn Any, Maintenance);

/// A serial, explicitly driven world. Storage order follows first registration,
/// never hash iteration. No allocator borrow spans user callbacks.
pub struct World {
    pub(crate) entities: Rc<RefCell<Entities>>,
    pub(crate) columns: Registry<ColumnOp>,
    pub(crate) resources: Registry,
    pub(crate) streams: Registry<fn(&mut dyn Any)>,
    pub(crate) scopes: Vec<Binding>,
    tick: Tick,
}

impl Default for World {
    fn default() -> Self {
        Self {
            entities: Rc::default(),
            columns: Registry::default(),
            resources: Registry::default(),
            streams: Registry::default(),
            scopes: Vec::new(),
            tick: Tick(1),
        }
    }
}

impl World {
    /// Empty world at tick one.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an immediately live empty entity.
    pub fn spawn(&mut self) -> Result<EntityId, EntityError> {
        self.entities.borrow_mut().spawn()
    }

    /// Reserve a non-live identity without attaching any components.
    pub fn reserve_entity(&mut self) -> Result<EntityId, EntityError> {
        self.entities.borrow_mut().reserve()
    }

    /// Activate all pending reservations for this world.
    pub fn flush_reserved(&mut self) {
        self.entities.borrow_mut().flush_reserved();
    }

    /// Whether this world currently owns a live entity with the given ID.
    pub fn is_alive(&self, id: EntityId) -> bool {
        self.entities.borrow().is_alive(id)
    }

    /// Visit live identities in ascending slot order, including empty entities.
    /// The callback may reserve new identities via a command buffer; reservations
    /// are not live and are never visited here.
    pub fn for_each_alive(&self, mut f: impl FnMut(EntityId)) {
        let mut start = 0;
        loop {
            // Release the allocator borrow before invoking user code.
            let next = self.entities.borrow().iter_alive_from(start).next();
            let Some(id) = next else { break };
            start = id.slot() as usize + 1;
            f(id);
        }
    }

    /// Replace `out` with the live identities in slot order. No allocation is
    /// needed when its capacity covers the live count.
    pub fn collect_alive_into(&self, out: &mut Vec<EntityId>) {
        let entities = self.entities.borrow();
        out.clear();
        out.reserve(entities.len());
        out.extend(entities.iter_alive());
    }

    /// Detach in column registration order, then free the entity. If a hook
    /// unwinds, completed removals stand and the entity remains live.
    pub fn despawn(&mut self, id: EntityId) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        self.maintain(Maintenance::Detach(id));
        self.entities.borrow_mut().despawn(id)
    }

    /// Current write tick. Reads and structural operations do not advance it.
    pub fn change_tick(&self) -> Tick {
        self.tick
    }

    /// Begin a new change interval. Panics rather than wrapping at `u64::MAX`.
    pub fn advance_tick(&mut self) -> Tick {
        self.tick.0 = self.tick.0.checked_add(1).expect("change clock exhausted");
        self.tick
    }

    fn maintain(&mut self, action: Maintenance) {
        for column in self.columns.slots() {
            (column.op)(column.data.as_mut(), action);
        }
    }

    fn ensure_column<T: 'static>(&mut self) -> &mut SparseSet<T> {
        self.columns
            .ensure::<SparseSet<T>>(|data, action| {
                let set = data
                    .downcast_mut::<SparseSet<T>>()
                    .expect("component column");
                match action {
                    Maintenance::Detach(id) => {
                        set.remove(id);
                    }
                    Maintenance::ClearLog => set.clear_removed(),
                }
            })
            .1
    }

    /// Read a registered column without creating one.
    pub fn storage<T: 'static>(&self) -> Option<&SparseSet<T>> {
        self.columns.get()
    }

    /// Attach or replace on a live entity. Replacements preserve `added` and
    /// invoke insert observers with the new value, not removal observers.
    pub fn insert<T: 'static>(&mut self, id: EntityId, value: T) -> Result<Option<T>, WorldError> {
        if !self.is_alive(id) {
            return Err(WorldError::NotAlive(id));
        }
        let tick = self.tick;
        self.ensure_column().insert(id, value, tick)
    }

    /// Detach and return a component if present.
    pub fn remove<T: 'static>(&mut self, id: EntityId) -> Option<T> {
        self.columns.get_mut::<SparseSet<T>>()?.remove(id)
    }

    /// Whether the exact entity has a component of type `T`.
    pub fn contains<T: 'static>(&self, id: EntityId) -> bool {
        self.get::<T>(id).is_some()
    }

    /// Shared component lookup.
    pub fn get<T: 'static>(&self, id: EntityId) -> Option<&T> {
        self.storage::<T>()?.get(id)
    }

    /// Exclusive component lookup. A read through this handle is not a write.
    pub fn get_mut<T: 'static>(&mut self, id: EntityId) -> Option<Mut<'_, T>> {
        self.columns
            .get_mut::<SparseSet<T>>()?
            .get_mut(id, self.tick)
    }

    /// Change metadata without an exclusive borrow.
    pub fn ticks<T: 'static>(&self, id: EntityId) -> Option<ChangeTicks> {
        self.storage::<T>()?.ticks(id)
    }

    /// Identities detached this frame, in removal order.
    pub fn removed<T: 'static>(&self) -> &[EntityId] {
        self.storage::<T>().map_or(&[], |s| s.removed().as_slice())
    }

    /// End the removal frame independently of change ticks or messages.
    pub fn rotate_removed(&mut self) {
        self.maintain(Maintenance::ClearLog);
    }

    /// Clear all removal logs, retaining capacity.
    pub fn clear_removed(&mut self) {
        self.rotate_removed();
    }

    /// Observe the newly stored value after every successful attachment or
    /// replacement. Observers run in registration order and cannot reenter
    /// this world; they can capture a deferred command buffer.
    pub fn on_insert<T: 'static>(&mut self, hook: impl FnMut(EntityId, &T) + 'static) {
        self.ensure_column::<T>().insert_hooks.push(Box::new(hook));
    }

    /// Observe the detached value on removal or despawn, after logging it.
    pub fn on_remove<T: 'static>(&mut self, hook: impl FnMut(EntityId, &T) + 'static) {
        self.ensure_column::<T>().remove_hooks.push(Box::new(hook));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "change clock exhausted")]
    fn ticks_cross_the_32_bit_boundary_but_never_wrap() {
        let mut world = World {
            tick: Tick(u64::from(u32::MAX)),
            ..World::new()
        };
        assert_eq!(world.advance_tick(), Tick(1 << 32));
        world.tick = Tick(u64::MAX);
        world.advance_tick();
    }
}
