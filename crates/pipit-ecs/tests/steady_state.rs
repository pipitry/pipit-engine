//! Test-only allocation probe. Count the test thread, not the test harness.
use pipit_ecs::{
    Commands, EntityId, MessageCursor, Schedule, ScopeId, Table, World as SparseWorld,
};
use std::hint::black_box;

fn count(run: impl FnOnce()) -> u64 {
    allocation_counter::measure(run).count_total
}

const ROWS: usize = 256;
const PASSES: usize = 4096;
const FRAME: ScopeId = ScopeId(1);
type World = Table<(usize, usize)>;

fn integrate(table: &mut World) -> Result<(), ()> {
    let (_, (xs, speeds)) = table.view_mut();
    for (x, speed) in xs.iter_mut().zip(speeds) {
        *x += *speed;
    }
    Ok(())
}

fn recycle(table: &mut World) -> Result<(), ()> {
    let old = table.view().0[0];
    let row = table.despawn(old).ok_or(())?;
    let fresh = table.spawn(row);
    if table.contains(old) || table.get(fresh).is_none() {
        return Err(());
    }
    *table.get_mut(fresh).ok_or(())?.0 += 1;
    Ok(())
}

fn positive_control() -> u64 {
    let control = count(|| {
        let mut bytes = black_box(vec![0u8; 32]);
        bytes.reserve(1024);
        black_box(bytes);
    });
    assert!(
        control >= 2,
        "the probe must see zeroed allocation and growth"
    );
    control
}

#[test]
fn reserved_table_and_registered_schedule_allocate_nothing() {
    let control = positive_control();
    let mut world = World::new();
    world.reserve(ROWS);
    let mut plan = Schedule::new(["step", "commit"]).unwrap();
    plan.add_system("commit", "recycle", recycle).unwrap();
    plan.add_system("step", "integrate", integrate).unwrap();

    let fill = count(|| {
        for _ in 0..ROWS {
            world.spawn((0, 1));
        }
    });
    let steady = count(|| {
        for _ in 0..PASSES {
            black_box(&plan).run(black_box(&mut world)).unwrap();
        }
    });
    let (_, (xs, _)) = world.view();
    assert_eq!(xs.iter().sum::<usize>(), (ROWS + 1) * PASSES);
    println!(
        "rows={ROWS} passes={PASSES} allocations: control={control} fill={fill} steady={steady}"
    );
    assert_eq!((fill, steady), (0, 0));
}

fn optional_rows(world: &mut SparseWorld, alive: &mut Vec<EntityId>) {
    world.collect_alive_into(alive);
    let mut visited = 0;
    world.for_each_alive(|id| {
        assert_eq!(alive[visited], id);
        visited += 1;
    });
    assert_eq!((visited, alive.len()), (ROWS, ROWS));
    world
        .query2_opt_mut::<u32, u16>()
        .unwrap()
        .for_each(|(_, n, extra)| {
            if let Some(mut extra) = extra {
                *extra = *n as u16;
            }
        });
    let mut matched = 0;
    world
        .query3_opt_mut::<i64, u32, u16>()
        .unwrap()
        .for_each(|(_, mut x, n, extra)| {
            if let Some(extra) = extra {
                assert_eq!(u32::from(*extra), *n);
                *x += i64::from(*extra);
                matched += 1;
            }
        });
    assert_eq!(matched, ROWS / 2);
    let (_, opt) = world.get2_opt_mut::<i64, u16>(alive[1]).unwrap().unwrap();
    assert!(opt.is_none());
    let (_, n, value) = world
        .get3_opt_mut_tracked::<i64, u32, u16>(alive[0])
        .unwrap()
        .unwrap();
    assert_eq!(*n, u32::from(*value.unwrap()));
    *world.resource_mut::<usize>().unwrap() = matched;
    world.reset_scope(FRAME);
    assert_eq!(world.resource::<usize>(), Some(&0));
}

fn frame(
    world: &mut SparseWorld,
    commands: &mut Commands,
    readers: &mut [MessageCursor<u64>; 2],
    alive: &mut Vec<EntityId>,
) {
    let step = world.advance_tick().0;
    world.rotate_removed();
    *world.get_mut::<i64>(alive[0]).unwrap() += 1;
    world
        .query2_mut::<u32, i64>()
        .unwrap()
        .for_each(|(_, mut n, x)| {
            *n += 1;
            black_box(*x);
        });
    world
        .query3_mut::<i64, bool, u32>()
        .unwrap()
        .for_each(|(_, mut x, mut flag, n)| {
            *x += i64::from(*n);
            flag.set_if_neq(*n % 2 == 0);
        });
    assert_eq!(world.query3::<bool, i64, u32>().count(), ROWS);
    optional_rows(world, alive);

    let temp = commands.spawn_empty().unwrap();
    commands.insert(temp, step);
    commands.queue(move |world| {
        let message = *world.get::<u64>(temp).unwrap();
        world.send_message(message);
    });
    commands.remove::<u64>(temp);
    commands.insert(temp, step + 1);
    commands.despawn(temp);
    assert!(commands.apply(world));
    assert_eq!(world.removed::<u64>(), [temp, temp]);
    world
        .resource_scope::<u64, _>(|world, total| {
            world.extend_messages([step + 1, step + 2]);
            assert!(world.messages_mut_existing::<u8>().is_none());
            let messages = world.messages_mut_existing::<u64>().unwrap();
            assert!(
                messages
                    .iter_current()
                    .copied()
                    .eq([step, step + 1, step + 2])
            );
            for reader in readers {
                assert!(!reader.is_empty(messages));
                let sum = reader.read(messages).copied().sum::<u64>();
                assert_eq!(sum, step * 3 + 3);
                *total += sum;
                reader.clear(messages);
            }
            if step.is_multiple_of(4) {
                assert_eq!(messages.drain_preserving_cursors().count(), 6);
            }
        })
        .unwrap();
    world.update_all_messages();
}

#[test]
fn warmed_world_and_capturing_command_pools_allocate_nothing() {
    let control = positive_control();
    let mut world = SparseWorld::new();
    world.insert_resource(0_u64);
    world.insert_resource(0_usize);
    world.register_scoped_reset::<usize>(FRAME);
    world.register_scoped_reset::<u8>(FRAME);
    let mut alive = Vec::with_capacity(ROWS);
    for i in 0..ROWS {
        let id = world.spawn().unwrap();
        alive.push(id);
        world.insert(id, i as i64).unwrap();
        world.insert(id, 0_u32).unwrap();
        world.insert(id, false).unwrap();
        if i % 2 == 0 {
            world.insert(id, 0_u16).unwrap();
        }
    }
    let mut commands = Commands::with_capacity(&world, 5);
    let mut readers = std::array::from_fn(|_| MessageCursor::new());
    for _ in 0..4 {
        frame(&mut world, &mut commands, &mut readers, &mut alive);
    }
    let steady = count(|| {
        for _ in 0..1000 {
            frame(
                black_box(&mut world),
                &mut commands,
                &mut readers,
                &mut alive,
            );
        }
    });
    assert_eq!(world.get::<u32>(alive[0]), Some(&1004));
    assert_eq!(readers.map(|r| r.next_seq()), [3012; 2]);
    assert_eq!(
        *world.resource::<u64>().unwrap(),
        (2..=1005).map(|t| 6 * (t + 1)).sum::<u64>()
    );
    println!("world rows={ROWS} frames=1000 allocations: control={control} steady={steady}");
    assert_eq!(steady, 0);
}
