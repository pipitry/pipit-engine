use pipit_ecs::{Commands, MessageCursor, Messages, ScopeId, World};
use std::panic::{AssertUnwindSafe, catch_unwind};

#[test]
fn resource_changes_and_loans_preserve_metadata() {
    let mut w = World::new();
    let start = w.change_tick();
    *w.init_resource::<i32>() = 4;
    w.advance_tick();
    assert!(!w.init_resource::<i32>().set_if_neq(4));
    assert!(!w.resource_mut::<i32>().unwrap().is_changed(start));
    assert!(w.resource_mut::<i32>().unwrap().set_if_neq(5));
    assert_eq!(w.insert_resource(6), Some(5));
    let sum = w.resource_scope::<i32, _>(|world, n| {
        assert!(!world.contains_resource::<i32>());
        assert_eq!(world.resource_scope::<i32, _>(|_, _| 99), None);
        *n += 2;
        world.insert_resource(*n as u64);
        *n * 2
    });
    assert_eq!(sum, Some(16));
    assert_eq!(w.resource::<i32>(), Some(&8));
    let ticks = w.resource_ticks::<i32>().unwrap();
    assert_eq!((ticks.added, ticks.changed), (start, w.change_tick()));
    w.resource_scope::<u64, _>(|world, n| {
        world.insert_resource(*n + 5);
    });
    assert_eq!(w.remove_resource::<u64>(), Some(13));
    assert!(w.remove_resource::<u64>().is_none());
}

#[test]
fn nested_resource_guards_restore_on_unwind_but_do_not_clobber_overrides() {
    let mut w = World::new();
    w.insert_resource(String::from("item"));
    w.insert_resource(2_u32);
    let result = catch_unwind(AssertUnwindSafe(|| {
        w.resource_scope::<String, _>(|world, text| {
            world.resource_scope::<u32, ()>(|world, count| {
                text.push('s');
                *count += 1;
                world.insert_resource(true);
                panic!("interrupt nested loan");
            });
        });
    }));
    assert!(result.is_err());
    assert_eq!(w.resource::<String>().map(String::as_str), Some("items"));
    assert_eq!(w.resource::<u32>(), Some(&3));
    let override_result = catch_unwind(AssertUnwindSafe(|| {
        w.resource_scope::<bool, ()>(|world, _| {
            world.insert_resource(false);
            panic!("keep replacement");
        });
    }));
    assert!(override_result.is_err());
    assert_eq!(w.resource::<bool>(), Some(&false));
}

#[test]
fn scoped_registration_is_inert_and_resets_only_present_members() {
    let mut w = World::new();
    let group = ScopeId(7);
    w.register_scoped_resource::<String>(group);
    w.register_scoped_messages::<u8>(group);
    w.clear_scope(group);
    assert!(w.messages::<u8>().is_none());
    assert!(w.resource::<String>().is_none());
    w.insert_resource(String::from("active"));
    w.send_message(3_u8);
    w.register_scoped_messages::<u8>(group);
    w.register_scoped_resource::<String>(group);
    w.register_scoped_resource::<u8>(ScopeId(8));
    w.insert_resource(4_u8);
    w.send_message(7_u32);
    let mut cursor = MessageCursor::new();
    assert_eq!(cursor.read(w.messages::<u8>().unwrap()).next(), Some(&3));
    w.clear_scoped_messages(group);
    assert!(w.messages::<u8>().unwrap().is_empty());
    assert_eq!(w.resource::<String>().unwrap(), "active");
    assert_eq!(w.send_message(5_u8), 1);
    w.clear_scope(group);
    assert!(!w.contains_resource::<String>());
    assert_eq!(w.resource::<u8>(), Some(&4));
    assert_eq!(w.messages::<u32>().unwrap().len(), 1);
    assert_eq!(w.send_message(6_u8), 2);
    assert!(cursor.read(w.messages::<u8>().unwrap()).copied().eq([6]));
}

#[test]
fn scoped_default_runs_once_per_exit_and_only_for_present_resources() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);
    struct Counted(usize);
    impl Default for Counted {
        fn default() -> Self {
            Self(CALLS.fetch_add(1, Ordering::Relaxed))
        }
    }

    let mut world = World::new();
    let scope = ScopeId(42);
    for _ in 0..3 {
        world.register_scoped_reset::<Counted>(scope);
    }
    world.reset_scope(scope);
    assert!(!world.contains_resource::<Counted>());
    world.insert_resource(Counted(99));
    assert_eq!(world.remove_resource::<Counted>().unwrap().0, 99);
    world.reset_scope(scope);
    assert!(world.resource_ticks::<Counted>().is_none());
    assert_eq!(CALLS.load(Ordering::Relaxed), 0);

    let added = world.advance_tick();
    world.insert_resource(Counted(7));
    world.resource_scope::<Counted, _>(|world, value| {
        world.reset_scope(scope);
        assert!(!world.contains_resource::<Counted>());
        assert_eq!(value.0, 7);
    });
    for expected in 0..2 {
        let now = world.advance_tick();
        world.reset_scope(scope);
        let ticks = world.resource_ticks::<Counted>().unwrap();
        assert_eq!((ticks.added, ticks.changed), (added, now));
        assert_eq!(world.resource::<Counted>().unwrap().0, expected);
    }
    assert_eq!(CALLS.load(Ordering::Relaxed), 2);
}

#[test]
fn cleanup_policies_are_local_to_each_scope_and_storage() {
    let mut w = World::default();
    let (left, right) = (ScopeId(1), ScopeId(2));
    w.insert_resource(19_i32);
    w.insert_resource(3_u8);
    w.insert_resource(true);
    w.insert_resource('x');
    w.send_message(5_i32);
    w.register_scoped_resource::<i32>(left);
    w.register_scoped_reset::<i32>(left);
    w.register_scoped_messages::<i32>(left);
    w.register_scoped_reset::<u8>(left);
    w.register_scoped_resource::<u8>(left);
    w.register_scoped_resource::<i32>(right);
    w.register_scoped_reset::<bool>(right);
    w.clear_scoped_messages(left);
    assert!(w.messages::<i32>().unwrap().is_empty());
    assert_eq!(w.resource::<i32>(), Some(&19));
    assert!(w.contains_resource::<u8>());
    w.send_message(6_i32);
    w.reset_scope(left);
    assert_eq!(w.resource::<i32>(), Some(&0));
    assert!(!w.contains_resource::<u8>());
    assert_eq!(w.resource::<bool>(), Some(&true));
    assert_eq!(w.send_message(7_i32), 2);
    w.clear_scope(right);
    assert!(!w.contains_resource::<i32>());
    assert_eq!(w.resource::<bool>(), Some(&false));
    assert_eq!(w.resource::<char>(), Some(&'x'));
    assert_eq!(w.messages::<i32>().unwrap().current(), [7]);
}

#[test]
fn current_views_and_cursor_clear_leave_other_readers_untouched() {
    let mut world = World::new();
    assert!(world.messages_mut_existing::<u16>().is_none());
    assert!(world.messages::<u16>().is_none());
    world.register_messages::<u16>();
    let stream = world.messages_mut_existing::<u16>().unwrap();
    let mut reader = MessageCursor::new();
    let mut peer = MessageCursor::new();
    assert!(reader.is_empty(stream));
    stream.send(1);
    stream.update();
    assert!(stream.current().is_empty());
    assert!(!reader.is_empty(stream));
    stream.send(2);
    stream.send(3);
    assert_eq!(peer.read(stream).next(), Some(&1));
    assert_eq!(stream.current(), [2, 3]);
    assert!(stream.iter_current().copied().eq([2, 3]));
    assert_eq!((reader.next_seq(), peer.next_seq()), (0, 1));
    reader.clear(stream);
    assert!(reader.is_empty(stream));
    assert_eq!(reader.next_seq(), 3);
    assert!(!peer.is_empty(stream));
    assert_eq!(stream.send(4), 3);
    assert!(reader.read(stream).copied().eq([4]));
    assert!(peer.read(stream).copied().eq([2, 3, 4]));
    assert_eq!(stream.current(), [2, 3, 4]);
}

#[test]
fn draining_both_frames_preserves_tail_and_skips_discarded_suffixes() {
    let mut stream = Messages::with_capacity(2);
    let [mut slow, mut fast] = std::array::from_fn(|_| MessageCursor::new());
    stream.send('a');
    stream.update();
    stream.send('b');
    fast.clear(&stream);
    assert!(stream.drain_preserving_cursors().eq(['a', 'b']));
    assert!(stream.is_empty() && slow.is_empty(&stream));
    assert_eq!(
        (slow.next_seq(), fast.next_seq(), stream.next_seq()),
        (0, 2, 2)
    );
    assert_eq!(stream.send('c'), 2);
    assert!(fast.read(&stream).copied().eq(['c']));
    stream.update();
    stream.send('d');
    assert_eq!(stream.drain_preserving_cursors().next(), Some('c'));
    assert!(stream.current().is_empty());
    assert!(fast.is_empty(&stream));
    assert_eq!(stream.send('e'), 4);
    for reader in [&mut slow, &mut fast] {
        assert!(!reader.is_empty(&stream));
        assert!(reader.read(&stream).copied().eq(['e']));
        assert_eq!(reader.next_seq(), 5);
    }
    stream.send('f');
    stream.update();
    stream.update();
    assert!(slow.is_empty(&stream));
    assert_eq!(slow.next_seq(), 5);
    slow.clear(&stream);
    assert_eq!(slow.next_seq(), 6);
}

#[test]
fn message_consumption_is_per_reader_not_per_step() {
    let mut world = World::new();
    let mut a = MessageCursor::<i32>::default();
    let mut b = MessageCursor::<i32>::new();
    world.extend_messages([10, 11]);
    world.update_messages(); // a frame with no simulation step
    world.register_messages::<i32>();
    assert_eq!(world.send_message(12), 2);
    let stream = world.messages().unwrap();
    assert_eq!(a.read(stream).next(), Some(&10));
    assert_eq!(a.next_seq(), 1);
    assert!(b.read(stream).copied().eq([10, 11, 12]));
    assert!(a.read(stream).copied().eq([11, 12]));
    for _ in 0..4 {
        world.advance_tick();
        assert!(a.read(world.messages().unwrap()).next().is_none());
        assert_eq!(world.messages::<i32>().unwrap().len(), 3);
    }
    world.update_all_messages();
    let mut late = MessageCursor::<i32>::new();
    assert!(late.read(world.messages().unwrap()).copied().eq([12]));
    world.update_all_messages();
    assert!(world.messages::<i32>().unwrap().is_empty());
    assert_eq!(world.send_message(13), 3);
    assert_eq!(b.read(world.messages().unwrap()).next(), Some(&13));
}

#[test]
fn clear_preserves_lagging_and_current_cursors() {
    let mut m = Messages::new();
    let mut first = MessageCursor::new();
    let mut lagging = MessageCursor::new();
    m.send('a');
    m.update();
    m.send('b');
    assert_eq!(first.read(&m).count(), 2);
    m.clear_preserving_cursors();
    assert_eq!(m.next_seq(), 2);
    assert_eq!(lagging.read(&m).count(), 0);
    assert_eq!(m.send('c'), 2);
    for cursor in [&mut first, &mut lagging] {
        assert!(cursor.read(&m).copied().eq(['c']));
        assert_eq!(cursor.next_seq(), 3);
    }
}

#[test]
fn fifo_flushes_world_reservations_before_every_operation_batch() {
    let mut w = World::new();
    let mut q = Commands::with_capacity(&w, 12);
    let reserved = w.reserve_entity().unwrap();
    let id = q.spawn_empty().unwrap();
    q.queue(move |w| assert!(w.is_alive(id) && w.is_alive(reserved)));
    for n in [3, 7] {
        q.insert(id, n);
        q.queue(move |w| {
            assert_eq!(w.get::<i32>(id), Some(&n));
            w.init_resource::<Vec<i32>>().push(n);
        });
    }
    q.remove::<i32>(id);
    q.queue(move |w| assert!(w.is_alive(id) && !w.contains::<i32>(id)));
    q.despawn(id);
    q.insert(id, 9);
    assert!(!q.apply(&mut World::new()));
    assert!(!w.is_alive(id));
    assert!(q.apply(&mut w));
    assert!(!w.is_alive(id));
    assert_eq!(w.removed::<i32>(), [id]);
    assert!(q.apply(&mut w));
    assert_eq!(w.resource::<Vec<i32>>().unwrap(), &[3, 7]);
    let next = q.spawn_empty().unwrap();
    assert_eq!(next.slot(), id.slot());
    q.insert(id, 10);
    assert!(q.apply(&mut w));
    assert!(!w.contains::<i32>(next));
}

#[test]
fn panic_in_a_pooled_command_leaves_the_suffix_consistent() {
    let mut w = World::default();
    let mut q = w.commands();
    for n in [1, 2, 3] {
        q.queue(move |w| {
            assert_ne!(n, 2);
            w.init_resource::<Vec<i32>>().push(n);
        });
    }
    assert!(catch_unwind(AssertUnwindSafe(|| q.apply(&mut w))).is_err());
    assert!(q.apply(&mut w));
    assert_eq!(w.remove_resource::<Vec<i32>>().unwrap(), [1, 3]);
}

#[test]
fn world_replacement_stops_commands_before_popping_the_suffix() {
    let mut w = World::new();
    let mut q = w.commands();
    let saved = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = saved.clone();
    q.queue(move |world| *slot.borrow_mut() = Some(std::mem::take(world)));
    for digit in [4, 2] {
        q.queue(move |world| {
            let mut n = world.init_resource::<i32>();
            *n = 10 * *n + digit;
        });
    }
    assert!(!q.apply(&mut w));
    assert_eq!(w.resource::<i32>(), None);
    let mut original = saved.take().unwrap();
    assert!(q.apply(&mut original));
    assert_eq!(original.resource::<i32>(), Some(&42));
}

#[test]
fn world_replacement_discards_loan_on_return_or_unwind() {
    for unwind in [false, true] {
        let mut w = World::new();
        w.advance_tick();
        w.insert_resource(17_u32);
        let result = catch_unwind(AssertUnwindSafe(|| {
            w.resource_scope::<u32, _>(|world, _| {
                *world = World::new();
                assert!(!unwind, "interrupt after replacement");
            })
            .unwrap();
        }));
        assert_eq!(result.is_err(), unwind);
        assert_eq!(w.resource_ticks::<u32>(), None);
        assert_eq!(w.resource::<u32>(), None);
    }
}
