use crate::{ChangeTicks, Entities, Messages, Mut, World, change::Tracked};
use std::{any::TypeId, cell::RefCell, rc::Rc};

/// Host-defined cleanup group. A type may be registered in several groups.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ScopeId(pub u64);

#[derive(Clone, Copy)]
pub(crate) struct Binding {
    scope: ScopeId,
    storage: TypeId,
    cleanup: Cleanup,
}

#[derive(Clone, Copy)]
enum Cleanup {
    Remove(fn(&mut World)),
    ResetDefault(fn(&mut World)),
    ClearMessages(fn(&mut World)),
}

struct Loan<'w, R: 'static> {
    world: &'w mut World,
    owner: Rc<RefCell<Entities>>,
    original: Option<Tracked<R>>,
}

impl<R> Drop for Loan<'_, R> {
    fn drop(&mut self) {
        if !Rc::ptr_eq(&self.owner, &self.world.entities) {
            return;
        }
        let tick = self.world.change_tick();
        let slot = self.world.resource_slot::<R>();
        if slot.is_none() {
            // The callback received a raw mutable reference through this tick.
            *slot = self.original.take().map(|mut entry| {
                entry.ticks.changed = tick;
                entry
            });
        }
    }
}

impl World {
    // Keep vacant slots after removal. Reinitialization and loans can reuse
    // exactly the same allocation even if the registry grows during a callback.
    fn resource_slot<R: 'static>(&mut self) -> &mut Option<Tracked<R>> {
        self.resources.ensure(()).1
    }

    fn stored<R: 'static>(&self) -> Option<&Tracked<R>> {
        self.resources.get::<Option<Tracked<R>>>()?.as_ref()
    }

    /// Store a singleton, returning any replaced value. Replacement keeps
    /// the insertion tick and marks the resource changed.
    pub fn insert_resource<R: 'static>(&mut self, value: R) -> Option<R> {
        let now = self.change_tick();
        let slot = self.resource_slot::<R>();
        if let Some(entry) = slot {
            return Some(entry.replace(value, now));
        }
        *slot = Some(Tracked::new(value, now));
        None
    }

    /// Shared singleton access. An outstanding loan counts as absent.
    pub fn resource<R: 'static>(&self) -> Option<&R> {
        Some(&self.stored::<R>()?.value)
    }

    /// Access a resource with write-on-dereference change tracking.
    pub fn resource_mut<R: 'static>(&mut self) -> Option<Mut<'_, R>> {
        let now = self.change_tick();
        Some(
            self.resources
                .get_mut::<Option<Tracked<R>>>()?
                .as_mut()?
                .borrow(now),
        )
    }

    /// Resource change metadata, if present.
    pub fn resource_ticks<R: 'static>(&self) -> Option<ChangeTicks> {
        Some(self.stored::<R>()?.ticks)
    }

    /// Remove an existing singleton, without initializing a vacant slot.
    pub fn remove_resource<R: 'static>(&mut self) -> Option<R> {
        Some(
            self.resources
                .get_mut::<Option<Tracked<R>>>()?
                .take()?
                .value,
        )
    }

    /// Whether this resource is currently accessible.
    pub fn contains_resource<R: 'static>(&self) -> bool {
        self.stored::<R>().is_some()
    }

    /// Initialize only on absence and return tracked exclusive access.
    pub fn init_resource<R: Default + 'static>(&mut self) -> Mut<'_, R> {
        let now = self.change_tick();
        self.resource_slot::<R>()
            .get_or_insert_with(|| Tracked::new(R::default(), now))
            .borrow(now)
    }

    /// Temporarily remove a resource so the callback can also use the world.
    /// The raw mutable loan counts as a write. Restoration on return or unwind
    /// preserves `added`, unless the callback replaced the resource or world.
    pub fn resource_scope<R: 'static, Out>(
        &mut self,
        f: impl FnOnce(&mut Self, &mut R) -> Out,
    ) -> Option<Out> {
        let original = self.resources.get_mut::<Option<Tracked<R>>>()?.take()?;
        let mut loan = Loan {
            owner: Rc::clone(&self.entities),
            world: self,
            original: Some(original),
        };
        Some(f(loan.world, &mut loan.original.as_mut()?.value))
    }

    fn bind<S: 'static>(&mut self, scope: ScopeId, cleanup: Cleanup) {
        let storage = TypeId::of::<S>();
        if let Some(binding) = self
            .scopes
            .iter_mut()
            .find(|b| b.scope == scope && b.storage == storage)
        {
            binding.cleanup = cleanup;
        } else {
            self.scopes.push(Binding {
                scope,
                storage,
                cleanup,
            });
        }
    }

    /// Register resource removal without creating, replacing or clearing `R`.
    /// Replaces any reset policy for this type in this scope only.
    pub fn register_scoped_resource<R: 'static>(&mut self, scope: ScopeId) {
        self.bind::<Tracked<R>>(
            scope,
            Cleanup::Remove(|world| {
                world.remove_resource::<R>();
            }),
        );
    }

    /// Reset `R` in place on scope exit, only if present at that time. The
    /// last registration for this resource and scope wins, without reordering.
    pub fn register_scoped_reset<R: Default + 'static>(&mut self, scope: ScopeId) {
        self.bind::<Tracked<R>>(
            scope,
            Cleanup::ResetDefault(|world| {
                if let Some(mut resource) = world.resource_mut::<R>() {
                    *resource = R::default();
                }
            }),
        );
    }

    /// Mark a stream for clearing; registration alone does not create it.
    pub fn register_scoped_messages<T: 'static>(&mut self, scope: ScopeId) {
        self.bind::<Messages<T>>(
            scope,
            Cleanup::ClearMessages(|world| {
                if let Some(stream) = world.messages_mut_existing::<T>() {
                    stream.clear_preserving_cursors();
                }
            }),
        );
    }

    fn clear_bindings(&mut self, scope: ScopeId, only_messages: bool) {
        for i in 0..self.scopes.len() {
            let binding = self.scopes[i];
            if binding.scope != scope {
                continue;
            }
            match binding.cleanup {
                Cleanup::ClearMessages(clear) => clear(self),
                Cleanup::Remove(apply) | Cleanup::ResetDefault(apply) if !only_messages => {
                    apply(self)
                }
                _ => {}
            }
        }
    }

    /// Remove or reset present resources and clear existing streams in registration
    /// order. Resets preserve the insertion tick and record a change at the current
    /// tick. Absent or loaned resources are skipped. Registrations survive exit.
    pub fn reset_scope(&mut self, scope: ScopeId) {
        self.clear_bindings(scope, false);
    }

    /// Alias for [`Self::reset_scope`], including default resets.
    pub fn clear_scope(&mut self, scope: ScopeId) {
        self.reset_scope(scope);
    }

    /// Clear only the existing streams in this scope, retaining sequences.
    pub fn clear_scoped_messages(&mut self, scope: ScopeId) {
        self.clear_bindings(scope, true);
    }
}
