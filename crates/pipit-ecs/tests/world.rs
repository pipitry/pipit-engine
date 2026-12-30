use pipit_ecs::{
    Entities, EntityError, EntityId, OverlapError, SparseSet, Tick, World, WorldError,
};
use std::{cell::RefCell, rc::Rc};

#[test]
fn reservations_and_generations_preserve_allocator_identity() {
    let mut ids = Entities::with_slot_limit(3);
    let pending = ids.reserve().unwrap();
    assert!(ids.is_empty());
    assert!(!ids.despawn(pending));
    let second = ids.spawn().unwrap();
    assert_eq!(ids.iter_alive().collect::<Vec<_>>(), [second]);
    let third = ids.reserve().unwrap();
    assert_eq!(ids.spawn(), Err(EntityError::SlotsExhausted));
    ids.flush_reserved();
    ids.flush_reserved();
    assert_eq!(ids.len(), 3);
    assert!(ids.despawn(second));
    assert!(ids.despawn(pending));
    let fresh = ids.spawn().unwrap();
    assert_eq!((fresh.slot(), fresh.generation()), (pending.slot(), 1));
    assert_eq!(fresh.to_bits(), 1 << 32);
    assert!(third < fresh);
    assert_eq!(ids.iter_alive().collect::<Vec<_>>(), [fresh, third]);
    assert!(!ids.is_alive(pending));
    let other = Entities::new().spawn().unwrap();
    assert_eq!(pending.to_bits(), other.to_bits());
    assert_ne!(pending, other);
}

#[test]
fn alive_traversal_uses_slot_order_and_releases_borrows_before_callbacks() {
    let mut w = World::new();
    let mut out = Vec::with_capacity(5);
    let stale = w.spawn().unwrap();
    let pending = w.reserve_entity().unwrap();
    let empty = w.spawn().unwrap();
    assert!(w.despawn(stale));
    out.push(stale);
    w.collect_alive_into(&mut out);
    assert_eq!(out, [empty]);
    let fresh = w.spawn().unwrap();
    assert!(fresh > empty && fresh.slot() < empty.slot());
    w.insert(fresh, true).unwrap();
    let mut queue = w.commands();
    let mut reservations = Vec::new();
    out.clear();
    w.for_each_alive(|id| {
        assert!(w.is_alive(id));
        out.push(id);
        reservations.push(queue.spawn_empty().unwrap());
    });
    assert_eq!(out, [fresh, empty]);
    w.collect_alive_into(&mut out);
    assert_eq!(out, [fresh, empty]);
    w.flush_reserved();
    w.collect_alive_into(&mut out);
    assert_eq!(
        out,
        [fresh, pending, empty, reservations[0], reservations[1]]
    );
    for &id in &out {
        assert!(w.despawn(id));
    }
    w.for_each_alive(|_| panic!("no live slots"));
    w.collect_alive_into(&mut out);
    assert!(out.is_empty());
}

#[test]
fn rejected_attachments_never_replace_a_live_row() {
    let mut w = World::new();
    let id = w.reserve_entity().unwrap();
    assert_eq!(w.insert(id, 7), Err(WorldError::NotAlive(id)));
    assert!(w.storage::<i32>().is_none());
    w.flush_reserved();
    w.insert(id, 8).unwrap();
    let foreign = World::new().spawn().unwrap();
    assert!(!w.despawn(foreign));
    assert_eq!(w.remove::<i32>(foreign), None);
    assert!(w.contains::<i32>(id));
    assert!(w.despawn(id));
    let current = w.spawn().unwrap();
    w.insert(current, 9).unwrap();
    for stale in [foreign, id] {
        assert_eq!(w.insert(stale, 1), Err(WorldError::NotAlive(stale)));
        assert!(w.get_mut::<i32>(stale).is_none());
        assert_eq!(w.get::<i32>(current), Some(&9));
    }

    let mut set = SparseSet::new();
    set.insert(id, 10, Tick(1)).unwrap();
    assert_eq!(
        set.insert(current, 11, Tick(2)),
        Err(WorldError::OccupiedSlot(id))
    );
    assert_eq!(set.remove(id), Some(10));
    assert!(set.is_empty());
}

#[test]
fn sparse_joins_match_identity_not_row_or_registration_order() {
    let mut w = World::new();
    let [a, b, c, d] = std::array::from_fn(|_| w.spawn().unwrap());
    for (id, v) in [(c, 30_u16), (a, 10), (b, 20)] {
        w.insert(id, v).unwrap();
    }
    for (id, v) in [(b, 2_i8), (a, 1), (d, 4), (c, 3)] {
        w.insert(id, v).unwrap();
    }
    w.insert(a, false).unwrap();
    w.insert(c, false).unwrap();
    assert_eq!(w.remove::<i8>(b), Some(2)); // c moves to the front
    assert_eq!(
        w.query::<i8>().map(|(id, _)| id).collect::<Vec<_>>(),
        [c, a, d]
    );
    let before = w.change_tick();
    w.advance_tick();
    let mut pair = w.query2_mut::<i8, u16>().unwrap();
    assert!(pair.get_mut(d).is_none());
    pair.for_each(|(_, mut x, mut y)| {
        *x += 1;
        *y *= 2;
    });
    let mut triple = w.query3_mut::<bool, u16, i8>().unwrap();
    let (mut flag, y, mut x) = triple.get_mut(c).unwrap();
    *flag = *y == 60;
    *x += 1;
    let mut seen = Vec::new();
    triple.for_each(|(id, mut flag, mut y, mut x)| {
        seen.push(id);
        *flag = !*flag;
        *y += 1;
        *x *= 2;
    });
    assert_eq!(seen, [a, c]);
    let rows: Vec<_> = w
        .query3::<i8, bool, u16>()
        .map(|(id, x, f, y)| (id, *x, *f, *y))
        .collect();
    assert_eq!(rows, [(c, 10, false, 61), (a, 4, true, 21)]);
    assert_eq!(w.ticks::<i8>(d).unwrap().changed, before);
    assert_eq!(w.query2::<i8, i8>().count(), 3);
    assert!(matches!(w.query2_mut::<i8, i8>(), Err(OverlapError)));
    assert!(matches!(w.query3_mut::<u32, i8, u32>(), Err(OverlapError)));
    w.query3_mut::<i8, u16, char>()
        .unwrap()
        .for_each(|_| panic!("missing column"));
    assert!(w.storage::<char>().is_none());
}

#[test]
fn optional_joins_do_not_create_missing_columns_or_match_invalid_handles()
-> Result<(), OverlapError> {
    let mut w = World::new();
    let stale = w.spawn().unwrap();
    let foreign = World::new().spawn().unwrap();
    w.insert(stale, 2_u8).unwrap();
    assert!(w.get2_opt_mut::<u8, i64>(foreign)?.is_none());
    w.despawn(stale);
    let id = w.spawn().unwrap();
    let reserved = w.reserve_entity().unwrap();
    w.insert(id, 8_u8).unwrap();
    assert!(w.get3_opt_mut::<u8, bool, i64>(id)?.is_none());
    assert!(w.get2_opt_mut::<u8, i64>(id)?.unwrap().1.is_none());
    w.query2_opt_mut::<u8, i64>()?.for_each(|(_, mut x, y)| {
        assert!(y.is_none());
        *x += 1;
    });
    w.insert(id, true).unwrap();
    for invalid in [foreign, stale, reserved] {
        assert!(w.get2_opt_mut::<u8, bool>(invalid)?.is_none());
        assert!(w.get3_opt_mut_tracked::<u8, bool, i64>(invalid)?.is_none());
    }
    let mut seen = 0;
    w.query3_opt_mut::<u8, bool, i64>()?
        .for_each(|(key, n, flag, opt)| {
            assert_eq!((key, *n, *flag, opt.is_none()), (id, 9, true, true));
            seen += 1;
        });
    assert_eq!(seen, 1);
    w.query2_opt_mut::<i64, u8>()?
        .for_each(|_| panic!("missing first"));
    w.query3_opt_mut::<bool, i64, u8>()?
        .for_each(|_| panic!("missing second"));
    assert!(w.storage::<i64>().is_none());
    Ok(())
}

#[test]
fn optional_batches_follow_first_dense_order_and_track_only_touched_columns()
-> Result<(), OverlapError> {
    let mut world = World::default();
    let [a, b, c, d] = std::array::from_fn(|_| world.spawn().unwrap());
    for id in [d, a] {
        world.insert(id, false).unwrap();
    }
    for id in [a, b, d] {
        world.insert(id, 10_u16).unwrap();
    }
    for (id, n) in [(c, 3), (b, 2), (a, 1)] {
        world.insert(id, n).unwrap();
    }
    let before = world.change_tick();
    let now = world.advance_tick();
    let mut pairs = world.query2_opt_mut::<i32, u16>()?;
    assert!(pairs.get_mut(d).is_none());
    assert!(pairs.get_mut(c).unwrap().1.is_none());
    let mut order = Vec::new();
    pairs.for_each(|(id, n, offset)| {
        order.push((id, offset.is_some()));
        if let Some(mut offset) = offset {
            *offset += *n as u16;
        }
    });
    assert_eq!(order, [(c, false), (b, true), (a, true)]);
    order.clear();
    let mut triples = world.query3_opt_mut::<i32, u16, bool>()?;
    assert!(triples.get_mut(c).is_none());
    assert!(!*triples.get_mut(a).unwrap().2.unwrap());
    triples.for_each(|(id, mut n, offset, flag)| {
        order.push((id, flag.is_some()));
        if let Some(mut flag) = flag {
            *flag = *offset == 11;
        } else {
            *n += i32::from(*offset);
        }
    });
    assert_eq!(order, [(b, false), (a, true)]);
    assert_eq!(world.get::<i32>(b), Some(&14));
    assert_eq!(world.get::<bool>(a), Some(&true));
    assert_eq!(world.ticks::<i32>(a).unwrap().changed, before);
    assert_eq!(world.ticks::<bool>(d).unwrap().changed, before);
    assert_eq!(world.ticks::<bool>(a).unwrap().changed, now);
    assert_eq!(world.ticks::<i32>(b).unwrap().changed, now);
    Ok(())
}

#[test]
fn raw_and_tracked_optional_rows_have_distinct_tick_contracts() -> Result<(), OverlapError> {
    let mut w = World::new();
    let id = w.spawn().unwrap();
    w.insert(id, 3_u32).unwrap();
    w.insert(id, 2_i16).unwrap();
    w.insert(id, false).unwrap();
    let start = w.change_tick();
    let first = w.advance_tick();
    let (x, y) = w.get2_opt_mut::<u32, i16>(id)?.unwrap();
    *y.unwrap() += *x as i16;
    let (n, m, enabled) = w.get3_opt_mut::<u32, i16, bool>(id)?.unwrap();
    *enabled.unwrap() = *m == 5 && *n == 3;
    let (mut n, m, flag) = w.get3_opt_mut_tracked::<u32, i16, bool>(id)?.unwrap();
    let flag = flag.unwrap();
    assert!(*flag && !flag.is_changed(start));
    assert!(!n.is_changed(start) && !m.is_changed(start));
    *n += *m as u32;
    let second = w.advance_tick();
    let (x, y) = w.get2_opt_mut_tracked::<u32, i16>(id)?.unwrap();
    assert_eq!(*x, 8);
    assert!(y.unwrap().set_if_neq(6));
    assert_eq!(w.ticks::<u32>(id).unwrap().changed, first);
    assert_eq!(w.ticks::<i16>(id).unwrap().changed, second);
    assert_eq!(w.ticks::<bool>(id).unwrap().changed, start);
    Ok(())
}

#[test]
fn overlapping_optional_columns_always_fail_before_row_lookup() {
    fn reject<A: 'static, B: 'static, C: 'static>(w: &mut World, id: EntityId) {
        assert!(matches!(w.query3_opt_mut::<A, B, C>(), Err(OverlapError)));
        assert_eq!(w.get3_opt_mut::<A, B, C>(id).err(), Some(OverlapError));
        assert_eq!(
            w.get3_opt_mut_tracked::<A, B, C>(id).err(),
            Some(OverlapError)
        );
    }
    let mut w = World::new();
    let id = w.spawn().unwrap();
    for populated in [false, true] {
        if populated {
            w.insert(id, true).unwrap();
            w.insert(id, 4_u32).unwrap();
        }
        assert!(matches!(
            w.query2_opt_mut::<bool, bool>(),
            Err(OverlapError)
        ));
        assert_eq!(w.get2_opt_mut::<bool, bool>(id).err(), Some(OverlapError));
        assert_eq!(
            w.get2_opt_mut_tracked::<bool, bool>(id).err(),
            Some(OverlapError)
        );
        reject::<bool, bool, u32>(&mut w, id);
        reject::<u32, bool, bool>(&mut w, id);
        reject::<bool, u32, bool>(&mut w, id);
    }
}

#[test]
fn ticks_distinguish_reads_replacements_and_reattachments() {
    let mut w = World::new();
    let id = w.spawn().unwrap();
    let start = w.change_tick();
    w.insert(id, 11).unwrap();
    assert!(w.get_mut::<i32>(id).unwrap().is_added(Tick::default()));
    let next = w.advance_tick();
    assert_eq!(w.get::<i32>(id), Some(&11));
    for (_, mut value) in w.query_mut::<i32>() {
        assert!(!value.set_if_neq(11));
        assert!(!value.is_changed(start));
        assert!(!value.is_added(start));
    }
    let mut value = w.get_mut::<i32>(id).unwrap();
    assert_eq!(*value, 11);
    assert!(!value.is_changed(start));
    *value += 1;
    assert!(value.is_changed(start));
    assert_eq!(w.ticks::<i32>(id).unwrap().changed, next);
    let replacement = w.advance_tick();
    assert_eq!(w.insert(id, 5), Ok(Some(12)));
    let ticks = w.ticks::<i32>(id).unwrap();
    assert_eq!((ticks.added, ticks.changed), (start, replacement));
    assert_eq!(w.remove::<i32>(id), Some(5));
    assert!(w.ticks::<i32>(id).is_none());
    w.insert(id, 6).unwrap();
    assert!(w.get_mut::<i32>(id).unwrap().is_added(next));
    assert!(w.despawn(id));
    assert_eq!(w.removed::<i32>(), [id, id]);
    w.rotate_removed();
    assert!(w.removed::<i32>().is_empty());
}

#[test]
fn observers_are_ordered_and_can_defer_without_reentry() {
    let mut w = World::new();
    let events = Rc::new(RefCell::new(Vec::new()));
    let deferred = Rc::new(RefCell::new(w.commands()));
    let queue = deferred.clone();
    let log = events.clone();
    w.on_remove::<bool>(move |_, value| log.borrow_mut().push(("flag", i32::from(*value))));
    for label in ["first", "second"] {
        let log = events.clone();
        w.on_insert::<i32>(move |_, n| log.borrow_mut().push((label, *n)));
    }
    let log = events.clone();
    w.on_remove::<i32>(move |id, n| {
        log.borrow_mut().push(("remove", *n));
        queue.borrow_mut().insert(id, true);
    });
    let id = w.spawn().unwrap();
    w.insert(id, 1).unwrap();
    w.insert(id, 2).unwrap();
    assert!(w.removed::<i32>().is_empty());
    w.remove::<i32>(id);
    w.remove::<i32>(id);
    assert!(!w.contains::<bool>(id));
    assert!(deferred.borrow_mut().apply(&mut w));
    w.insert(id, 3).unwrap();
    w.despawn(id);
    assert_eq!(
        *events.borrow(),
        [
            ("first", 1),
            ("second", 1),
            ("first", 2),
            ("second", 2),
            ("remove", 2),
            ("first", 3),
            ("second", 3),
            ("flag", 1),
            ("remove", 3),
        ]
    );
    assert_eq!(w.removed::<bool>(), [id]);
    assert!(deferred.borrow_mut().apply(&mut w));
    assert_eq!(w.query::<bool>().count(), 0);
}
