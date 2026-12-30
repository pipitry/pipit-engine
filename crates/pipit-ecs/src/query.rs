use crate::{EntityId, Mut, SparseSet, Tick, World};
use std::{
    any::{Any, TypeId},
    error::Error,
    fmt,
};

/// An exclusive query requested the same component type more than once.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OverlapError;

impl fmt::Display for OverlapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("overlapping mutable component types")
    }
}

impl Error for OverlapError {}

/// Disjoint exclusive columns. Each callback borrows one matching row only;
/// sparse indices need not be aligned and no reference list is materialized.
pub struct Query2Mut<'w, A, B> {
    tick: Tick,
    columns: Option<(&'w mut SparseSet<A>, &'w mut SparseSet<B>)>,
}

impl<A, B> Query2Mut<'_, A, B> {
    /// Visit the intersection in the first column's dense order.
    pub fn for_each(self, mut visit: impl FnMut((EntityId, Mut<'_, A>, Mut<'_, B>))) {
        let Some((a, b)) = self.columns else { return };
        for (id, x) in a.iter_mut(self.tick) {
            if let Some(y) = b.get_mut(id, self.tick) {
                visit((id, x, y));
            }
        }
    }

    /// Borrow just one matching row from both columns.
    pub fn get_mut(&mut self, id: EntityId) -> Option<(Mut<'_, A>, Mut<'_, B>)> {
        let (a, b) = self.columns.as_mut()?;
        Some((a.get_mut(id, self.tick)?, b.get_mut(id, self.tick)?))
    }
}

type Triple<'w, A, B, C> = (
    &'w mut SparseSet<A>,
    &'w mut SparseSet<B>,
    &'w mut SparseSet<C>,
);

/// Three disjoint exclusive columns with row-scoped access.
pub struct Query3Mut<'w, A, B, C> {
    tick: Tick,
    columns: Option<Triple<'w, A, B, C>>,
}

impl<A, B, C> Query3Mut<'_, A, B, C> {
    /// Visit the intersection in the first column's dense order.
    pub fn for_each(self, mut visit: impl FnMut((EntityId, Mut<'_, A>, Mut<'_, B>, Mut<'_, C>))) {
        let Some((a, b, c)) = self.columns else {
            return;
        };
        for (id, x) in a.iter_mut(self.tick) {
            if let Some(y) = b.get_mut(id, self.tick)
                && let Some(z) = c.get_mut(id, self.tick)
            {
                visit((id, x, y, z));
            }
        }
    }

    /// Borrow just one matching row from all three columns.
    pub fn get_mut(&mut self, id: EntityId) -> Option<(Mut<'_, A>, Mut<'_, B>, Mut<'_, C>)> {
        let (a, b, c) = self.columns.as_mut()?;
        Some((
            a.get_mut(id, self.tick)?,
            b.get_mut(id, self.tick)?,
            c.get_mut(id, self.tick)?,
        ))
    }
}

type Column<'w, T> = Option<&'w mut SparseSet<T>>;
type PairMut<'w, A, B> = (Mut<'w, A>, Option<Mut<'w, B>>);
type TripleMut<'w, A, B, C> = (Mut<'w, A>, Mut<'w, B>, Option<Mut<'w, C>>);
type RowResult<R> = Result<Option<R>, OverlapError>;

fn lookup<T>(column: Column<'_, T>, id: EntityId, tick: Tick) -> Option<Mut<'_, T>> {
    column?.get_mut(id, tick)
}

/// All rows of `A`, with `B` borrowed only when attached to the same identity.
pub struct Query2OptMut<'w, A, B> {
    tick: Tick,
    first: Column<'w, A>,
    last: Column<'w, B>,
}

impl<'w, A, B> Query2OptMut<'w, A, B> {
    /// Visit in `A`'s dense order. Only mutable dereferences mark changes.
    pub fn for_each(mut self, mut visit: impl FnMut((EntityId, Mut<'_, A>, Option<Mut<'_, B>>))) {
        let Some(first) = self.first else { return };
        for (id, a) in first.iter_mut(self.tick) {
            visit((id, a, lookup(self.last.as_deref_mut(), id, self.tick)));
        }
    }

    /// Borrow one row, returning `None` only if `A` is absent.
    pub fn get_mut(&mut self, id: EntityId) -> Option<PairMut<'_, A, B>> {
        Query2OptMut {
            tick: self.tick,
            first: self.first.as_deref_mut(),
            last: self.last.as_deref_mut(),
        }
        .into_row(id)
    }

    fn into_row(self, id: EntityId) -> Option<PairMut<'w, A, B>> {
        Some((
            self.first?.get_mut(id, self.tick)?,
            lookup(self.last, id, self.tick),
        ))
    }
}

/// The intersection of `A` and `B` with an optional `C` per matching row.
pub struct Query3OptMut<'w, A, B, C> {
    required: Query2Mut<'w, A, B>,
    last: Column<'w, C>,
}

impl<'w, A, B, C> Query3OptMut<'w, A, B, C> {
    /// Visit in `A`'s dense order. Reading any of the handles leaves its ticks intact.
    pub fn for_each(
        mut self,
        mut visit: impl FnMut((EntityId, Mut<'_, A>, Mut<'_, B>, Option<Mut<'_, C>>)),
    ) {
        let tick = self.required.tick;
        self.required.for_each(|(id, a, b)| {
            visit((id, a, b, lookup(self.last.as_deref_mut(), id, tick)));
        });
    }

    /// Borrow one row if both required components are present.
    pub fn get_mut(&mut self, id: EntityId) -> Option<TripleMut<'_, A, B, C>> {
        let tick = self.required.tick;
        let (a, b) = self.required.get_mut(id)?;
        Some((a, b, lookup(self.last.as_deref_mut(), id, tick)))
    }

    fn into_row(self, id: EntityId) -> Option<TripleMut<'w, A, B, C>> {
        let tick = self.required.tick;
        let (a, b) = self.required.columns?;
        Some((
            a.get_mut(id, tick)?,
            b.get_mut(id, tick)?,
            lookup(self.last, id, tick),
        ))
    }
}

fn column<T: 'static>(data: &mut dyn Any) -> &mut SparseSet<T> {
    data.downcast_mut().expect("registered sparse set")
}

impl World {
    /// Iterate a column in dense order. Unregistered columns are empty.
    pub fn query<T: 'static>(&self) -> impl Iterator<Item = (EntityId, &T)> {
        self.storage::<T>().into_iter().flat_map(SparseSet::iter)
    }

    /// Visit a column exclusively, tracking only mutable dereferences.
    pub fn query_mut<T: 'static>(&mut self) -> impl Iterator<Item = (EntityId, Mut<'_, T>)> {
        let now = self.change_tick();
        self.columns
            .get_mut::<SparseSet<T>>()
            .into_iter()
            .flat_map(move |s| s.iter_mut(now))
    }

    /// Join by identity, preserving the first column's dense order.
    pub fn query2<A: 'static, B: 'static>(&self) -> impl Iterator<Item = (EntityId, &A, &B)> {
        let b = self.storage::<B>();
        self.query::<A>()
            .filter_map(move |(id, x)| Some((id, x, b?.get(id)?)))
    }

    /// Read the intersection of three columns in first-column order.
    pub fn query3<A: 'static, B: 'static, C: 'static>(
        &self,
    ) -> impl Iterator<Item = (EntityId, &A, &B, &C)> {
        let c = self.storage::<C>();
        self.query2::<A, B>()
            .filter_map(move |(id, x, y)| Some((id, x, y, c?.get(id)?)))
    }

    fn disjoint<const N: usize>(
        &mut self,
        types: [TypeId; N],
    ) -> Result<Option<[&mut dyn Any; N]>, OverlapError> {
        for (i, ty) in types.iter().enumerate() {
            if types[..i].contains(ty) {
                return Err(OverlapError);
            }
        }
        Ok(self.columns.distinct(types))
    }

    /// Borrow two distinct columns in constant space, even for empty queries.
    pub fn query2_mut<A: 'static, B: 'static>(
        &mut self,
    ) -> Result<Query2Mut<'_, A, B>, OverlapError> {
        let tick = self.change_tick();
        let columns = self
            .disjoint([TypeId::of::<SparseSet<A>>(), TypeId::of::<SparseSet<B>>()])?
            .map(|[a, b]| (column(a), column(b)));
        Ok(Query2Mut { tick, columns })
    }

    /// Borrow three distinct columns. Overlap is an error even for absent types.
    pub fn query3_mut<A: 'static, B: 'static, C: 'static>(
        &mut self,
    ) -> Result<Query3Mut<'_, A, B, C>, OverlapError> {
        let tick = self.change_tick();
        let columns = self
            .disjoint([
                TypeId::of::<SparseSet<A>>(),
                TypeId::of::<SparseSet<B>>(),
                TypeId::of::<SparseSet<C>>(),
            ])?
            .map(|[a, b, c]| (column(a), column(b), column(c)));
        Ok(Query3Mut { tick, columns })
    }

    // Even an unregistered optional column must not alias a required one.
    fn missing_optional<T: 'static>(&self, required: &[TypeId]) -> Result<bool, OverlapError> {
        if required.contains(&TypeId::of::<T>()) {
            return Err(OverlapError);
        }
        Ok(self.storage::<T>().is_none())
    }

    /// Borrow every `A` and its optional `B`. Missing columns are not registered.
    /// Repeated types are rejected even in an empty world.
    pub fn query2_opt_mut<A: 'static, B: 'static>(
        &mut self,
    ) -> Result<Query2OptMut<'_, A, B>, OverlapError> {
        let tick = self.change_tick();
        let (first, last) = if self.missing_optional::<B>(&[TypeId::of::<A>()])? {
            (self.columns.get_mut(), None)
        } else {
            self.query2_mut::<A, B>()?.columns.unzip()
        };
        Ok(Query2OptMut { tick, first, last })
    }

    /// Borrow matching `A` and `B` rows, including those without `C`.
    /// All three types must be distinct, even when unregistered.
    pub fn query3_opt_mut<A: 'static, B: 'static, C: 'static>(
        &mut self,
    ) -> Result<Query3OptMut<'_, A, B, C>, OverlapError> {
        if self.missing_optional::<C>(&[TypeId::of::<A>(), TypeId::of::<B>()])? {
            return Ok(Query3OptMut {
                required: self.query2_mut()?,
                last: None,
            });
        }
        let Query3Mut { tick, columns } = self.query3_mut::<A, B, C>()?;
        let (columns, last) = columns.map(|(a, b, c)| ((a, b), c)).unzip();
        Ok(Query3OptMut {
            required: Query2Mut { tick, columns },
            last,
        })
    }

    /// Single-row optional join. Only mutable dereferences mark changes.
    pub fn get2_opt_mut_tracked<A: 'static, B: 'static>(
        &mut self,
        id: EntityId,
    ) -> RowResult<PairMut<'_, A, B>> {
        Ok(self.query2_opt_mut()?.into_row(id))
    }

    /// Single-row tracked join requiring `A` and `B`, but not `C`.
    pub fn get3_opt_mut_tracked<A: 'static, B: 'static, C: 'static>(
        &mut self,
        id: EntityId,
    ) -> RowResult<TripleMut<'_, A, B, C>> {
        Ok(self.query3_opt_mut()?.into_row(id))
    }

    /// Borrow raw references to `A` and optional `B`. This is **untracked**:
    /// neither reads nor writes update ticks. Use [`Self::get2_opt_mut_tracked`]
    /// for writes that change observers should see.
    pub fn get2_opt_mut<A: 'static, B: 'static>(
        &mut self,
        id: EntityId,
    ) -> RowResult<(&mut A, Option<&mut B>)> {
        Ok(self
            .get2_opt_mut_tracked::<A, B>(id)?
            .map(|(a, b)| (a.into_untracked(), b.map(Mut::into_untracked))))
    }

    /// Borrow raw references to `A`, `B` and optional `C`. This is **untracked**:
    /// even writes leave ticks unchanged. Use [`Self::get3_opt_mut_tracked`]
    /// when change tracking is required.
    pub fn get3_opt_mut<A: 'static, B: 'static, C: 'static>(
        &mut self,
        id: EntityId,
    ) -> RowResult<(&mut A, &mut B, Option<&mut C>)> {
        Ok(self.get3_opt_mut_tracked::<A, B, C>(id)?.map(|(a, b, c)| {
            (
                a.into_untracked(),
                b.into_untracked(),
                c.map(Mut::into_untracked),
            )
        }))
    }
}
