use pipit_physics::{math::Transform2d, *};
use std::time::Duration;

fn flight(fps: u64) -> (FixedClock, FixedMotion, Transform2d) {
    let mut world = PhysicsWorld::default();
    let body = world.bodies.spawn((
        FixedMotion::new(Vec2::Y * 2.),
        FixedVelocity::ballistic(Vec2::new(3.25, 4.5), -9.8),
    ));
    let mut pose = Transform2d::from_xyz(0., 0., 7.);
    for frame in 1..=3 * fps {
        let elapsed = frame * SECOND / fps - (frame - 1) * SECOND / fps;
        world.run_frame(Duration::from_nanos(elapsed), |world| {
            world.bodies.get(body).unwrap().0.publish_native(&mut pose);
        });
    }
    (world.clock, *world.bodies.get(body).unwrap().0, pose)
}

#[test]
fn replay_is_identical_across_frame_rates_and_preserves_wide_displacement() {
    let baseline = flight(60);
    assert_eq!(baseline.0.step(), 180);
    assert_eq!(baseline.2.translation.z, 7.);
    assert_eq!(flight(17), baseline);
    assert_eq!(flight(144), baseline);
    let mut body = FixedMotion::new(Vec2::X * -1500.);
    body.integrate(&mut FixedVelocity::linear(Vec2::X * 3000.), Step::SECOND);
    assert_eq!(body.position, point(Vec2::X * 1500.));
    let mut world = PhysicsWorld::default();
    let id = world.bodies.spawn((
        FixedMotion::new(Vec2::X * -1500.),
        FixedVelocity::linear(Vec2::X * 3000.),
    ));
    step_physics(&mut world, HZ.into());
    assert_eq!(world.bodies.get(id).unwrap().0.position, body.position);
}

#[test]
fn only_ballistic_velocity_changes_before_publication() {
    let mut world = PhysicsWorld::default();
    let [flat, falling] = [0., -3600.].map(|gravity| {
        world.bodies.spawn((
            FixedMotion::default(),
            FixedVelocity::ballistic(Vec2::new(60., 120.), gravity),
        ))
    });
    let mut pose = Transform2d::default();
    for (x, height) in [(1., 1.), (2., 1.), (3., 0.), (4., -2.)] {
        step_physics(&mut world, 1);
        for (id, y, speed) in [(flat, x * 2., 120.), (falling, height, 120. - x * 60.)] {
            let (body, velocity) = world.bodies.get(id).unwrap();
            body.publish_native(&mut pose);
            assert_eq!(velocity.linear.to_array(), [60., speed]);
            assert_eq!(body.position, point(Vec2::new(x, y)));
            assert_eq!(pose.translation.truncate().to_array(), [x, y]);
        }
    }
}

#[test]
fn exact_ticks_ignore_credit_and_interrupted_catchup_discards_remaining_work() {
    let mut world = PhysicsWorld::default();
    step_physics(&mut world, MAX_STEPS + 4);
    assert_eq!(world.clock.credit(), INITIAL_CREDIT);
    assert_eq!(world.clock.accumulate(Duration::from_millis(25)), 1);
    let saved = world.clock.credit();
    step_physics(&mut world, 3);
    assert_eq!(
        (world.clock.step(), world.clock.credit()),
        (MAX_STEPS + 7, saved)
    );
    for stop in [1, 2] {
        world.clock = FixedClock::default();
        let mut trace = Vec::new();
        world.clock.run_frame(Duration::from_millis(100), |tick| {
            trace.push(tick.step());
            tick.step() < stop
        });
        assert_eq!(trace, (1..=stop).collect::<Vec<_>>());
        assert_eq!(world.clock.credit(), INITIAL_CREDIT);
        assert!(!world.clock.consume());
        assert_eq!(world.clock.step(), stop);
    }
}

#[test]
fn clock_replacement_inside_publication_stops_both_drivers_immediately() {
    for stop in [1, 2] {
        let mut world = PhysicsWorld::default();
        let id = world
            .bodies
            .spawn((FixedMotion::default(), FixedVelocity::linear(Vec2::X * 60.)));
        let mut trace = Vec::new();
        let reset = |w: &mut PhysicsWorld| {
            trace.push(w.clock.step());
            if w.clock.step() == stop {
                w.clock = FixedClock::default();
            }
        };
        if stop == 1 {
            world.run_frame(Duration::from_millis(100), reset);
        } else {
            world.run_ticks_with(5, reset);
        }
        assert_eq!(trace, (1..=stop).collect::<Vec<_>>());
        assert_eq!(world.clock, FixedClock::default());
        assert_eq!(
            world.bodies.get(id).unwrap().0.position,
            point(Vec2::X * stop as f32)
        );
    }
}

#[test]
fn vertical_stop_then_spawn_sync_does_not_sweep_from_origin() {
    let mut motion = FixedMotion::default();
    let mut speed = 32.;
    for _ in 0..7 {
        motion.advance_y(&mut speed, -61., Step::TICK);
    }
    assert_ne!(motion.gravity_carry(), 0);
    assert_ne!(motion.vertical_rate(), 0);
    motion.stop_y();
    assert_eq!(
        (
            motion.carry().y,
            motion.gravity_carry(),
            motion.vertical_rate()
        ),
        (0, 0, 0)
    );
    let previous = motion.start(Vec2::new(-4., 0.5));
    let mut v = FixedVelocity::ballistic(Vec2::new(-6., 2.), -61.);
    motion.integrate(&mut v, Step::TICK);
    let blocker = Bounds::rect(Rect::from_center_size(Vec2::new(-2., 0.25), Vec2::ONE));
    let hits = |from| {
        Segment::from_raw(from, motion.position, raw(0.1))
            .clip(blocker)
            .is_some()
    };
    assert!(hits(IVec2::ZERO));
    assert!(!hits(previous));
    assert_ne!(motion.gravity_carry(), 0);
    v.gravity = 0.;
    motion.integrate(&mut v, Step::TICK);
    assert_eq!((motion.vertical_rate(), motion.gravity_carry()), (0, 0));
}
