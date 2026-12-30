#![forbid(unsafe_code)]

use pipit_headless::{
    EngineRunner, WakeEvent, WakePolicy, clock,
    ecs::{Schedule, Table},
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Move,
    Sample,
}

struct World {
    bodies: Table<(i64, i64)>,
    sum: i64,
}

fn main() {
    let mut schedule =
        Schedule::<_, World, &'static str>::new([Phase::Move, Phase::Sample]).unwrap();
    schedule
        .add_system(Phase::Sample, "sample", |world| {
            let (_, (positions, _)) = world.bodies.view();
            world.sum += positions.iter().sum::<i64>();
            Ok(())
        })
        .unwrap();
    schedule
        .add_system(Phase::Move, "move", |world| {
            let (_, (positions, speeds)) = world.bodies.view_mut();
            for (position, speed) in positions.iter_mut().zip(speeds) {
                *position += *speed;
            }
            Ok(())
        })
        .unwrap();

    let mut bodies = Table::with_capacity(2);
    let first = bodies.spawn((0, 3));
    bodies.spawn((10, -1));
    let mut runner = EngineRunner::new(Duration::ZERO, World { bodies, sum: 0 }, schedule);
    let mut ticks = 0;
    for ms in (10..=1000).step_by(10) {
        let frame = runner
            .advance(
                Duration::from_millis(ms),
                WakePolicy::Reactive,
                WakeEvent::Idle,
                |_| panic!("no drawing in this example"),
            )
            .unwrap();
        assert!(!frame.draw_requested());
        ticks += frame.ticks();
    }
    let world = runner.world();
    let position = *world.bodies.get(first).unwrap().0;
    assert_eq!(ticks, u64::from(clock::HZ));
    assert_eq!((position, world.sum), (180, 4260));
    println!(
        "polls=100 ticks={ticks} first={position} sum={} requests=0",
        world.sum
    );
}
