use crate::{Entities, EntityError, EntityId, World, registry::Registry};
use std::{any::Any, cell::RefCell, collections::VecDeque, rc::Rc};

type Run = fn(&mut dyn Any, &mut World);

/// Reusable, world-bound FIFO. Each concrete command type has a reusable
/// value queue; the global FIFO holds only indices into those queues. Thus
/// even capturing closures do not require a box per command.
pub struct Commands {
    entities: Rc<RefCell<Entities>>,
    order: VecDeque<usize>,
    pools: Registry<Run>,
}

impl Commands {
    /// Bind a buffer without borrowing the world for its lifetime.
    pub fn new(world: &World) -> Self {
        Self::with_capacity(world, 0)
    }

    /// Preallocate FIFO entries. Per-type pools grow to their high-water mark.
    pub fn with_capacity(world: &World, capacity: usize) -> Self {
        Self {
            entities: Rc::clone(&world.entities),
            order: VecDeque::with_capacity(capacity),
            pools: Registry::default(),
        }
    }

    /// Reserve immediately. Reservations belong to the world, not this queue;
    /// any flush for that world activates them, even if the buffer is dropped.
    pub fn spawn_empty(&mut self) -> Result<EntityId, EntityError> {
        self.entities.borrow_mut().reserve()
    }

    /// Enqueue a despawn. Stale identities are harmless.
    pub fn despawn(&mut self, id: EntityId) {
        self.queue(move |world| {
            world.despawn(id);
        });
    }

    /// Enqueue an attachment. If already despawned when applied, skip it.
    pub fn insert<T: 'static>(&mut self, id: EntityId, value: T) {
        self.queue(move |world| {
            let _ = world.insert(id, value);
        });
    }

    /// Enqueue a removal if still present when applied.
    pub fn remove<T: 'static>(&mut self, id: EntityId) {
        self.queue(move |world| {
            world.remove::<T>(id);
        });
    }

    /// Append a one-shot operation at the current FIFO position.
    pub fn queue<F: FnOnce(&mut World) + 'static>(&mut self, operation: F) {
        let (index, pool) = self.pools.ensure::<VecDeque<F>>(|data, world| {
            let pool = data.downcast_mut::<VecDeque<F>>().expect("command pool");
            let run = pool.pop_front().expect("queued command");
            run(world);
        });
        pool.push_back(operation);
        self.order.push_back(index);
    }

    /// Flush all world reservations, then apply in enqueue order. Returns false
    /// on a world mismatch, including replacement inside a command. A mismatch
    /// or panic leaves the unstarted suffix queued for the original world.
    pub fn apply(&mut self, world: &mut World) -> bool {
        if !Rc::ptr_eq(&self.entities, &world.entities) {
            return false;
        }
        world.flush_reserved();
        while Rc::ptr_eq(&self.entities, &world.entities) {
            let Some(index) = self.order.pop_front() else {
                return true;
            };
            let pool = &mut self.pools.slots()[index];
            (pool.op)(pool.data.as_mut(), world);
        }
        false
    }
}

impl World {
    /// Create an independently owned command buffer for this world.
    pub fn commands(&self) -> Commands {
        Commands::new(self)
    }
}
