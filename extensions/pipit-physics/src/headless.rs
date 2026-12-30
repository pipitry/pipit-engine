//! Native fixed-step host. No external transform synchronization or wall clock.
use crate::{FixedClock, FixedMotion, FixedTimer, FixedVelocity, Step};
use pipit_ecs::Table;
use std::{convert::Infallible, time::Duration};

/// Only timers explicitly placed in `countdowns` are decremented.
#[derive(Default)]
pub struct PhysicsWorld {
    pub clock: FixedClock,
    pub bodies: Table<(FixedMotion, FixedVelocity)>,
    pub countdowns: Table<(FixedTimer,)>,
}

impl PhysicsWorld {
    fn tick(&mut self) {
        self.clock.advance_step();
        self.integrate();
    }

    fn integrate(&mut self) {
        let (_, (motions, velocities)) = self.bodies.view_mut();
        for (motion, velocity) in motions.iter_mut().zip(velocities) {
            motion.integrate(velocity, Step::TICK);
        }
        let (_, (timers,)) = self.countdowns.view_mut();
        for timer in timers {
            timer.spend(Step::TICK);
        }
    }

    /// Publish each due tick before continuing catch-up. A clock replacement
    /// inside `publish` (for example, restarting a simulation) ends this frame.
    pub fn run_frame(&mut self, delta: Duration, publish: impl FnMut(&mut Self)) {
        let steps = self.clock.accumulate(delta);
        self.drive(steps, true, publish);
    }

    /// Exact replay with the same clock replacement rule, preserving frame credit.
    pub fn run_ticks_with(&mut self, steps: u64, publish: impl FnMut(&mut Self)) {
        self.drive(steps, false, publish);
    }

    fn drive(&mut self, steps: u64, consume: bool, mut publish: impl FnMut(&mut Self)) {
        for _ in 0..steps {
            if consume {
                if !self.clock.consume() {
                    break;
                }
                self.integrate();
            } else {
                self.tick();
            }
            let tick = self.clock;
            publish(self);
            if self.clock != tick {
                break;
            }
        }
    }
}

/// Register directly in a [`pipit_ecs::Schedule`] for one fixed tick per pass.
pub fn physics_tick(world: &mut PhysicsWorld) -> Result<(), Infallible> {
    world.tick();
    Ok(())
}

/// The native host and, until B5, the legacy plugin world accept exact steps.
pub trait PhysicsHost {
    fn run_ticks(&mut self, steps: u64);
}

impl PhysicsHost for PhysicsWorld {
    fn run_ticks(&mut self, steps: u64) {
        self.run_ticks_with(steps, |_| {});
    }
}

/// Advance exactly `steps` ticks without consuming frame credit.
pub fn step_physics(world: &mut impl PhysicsHost, steps: u64) {
    world.run_ticks(steps);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Vec2, point, rate};
    use pipit_ecs::Schedule;

    #[test]
    fn tracked_velocity_only_takes_a_write_guard_for_nonzero_gravity() {
        struct Tracked<'a>(&'a mut FixedVelocity, &'a mut bool);
        impl std::ops::Deref for Tracked<'_> {
            type Target = FixedVelocity;
            fn deref(&self) -> &FixedVelocity {
                self.0
            }
        }
        impl std::ops::DerefMut for Tracked<'_> {
            fn deref_mut(&mut self) -> &mut FixedVelocity {
                *self.1 = true;
                self.0
            }
        }
        for gravity in [0., -3600.] {
            let mut body = FixedMotion::default();
            let mut speed = FixedVelocity::ballistic(Vec2::new(60., 120.), gravity);
            for step in [Step::ZERO, Step::TICK, Step::TICK] {
                let mut wrote = false;
                body.integrate_tracked(Tracked(&mut speed, &mut wrote), step);
                assert_eq!(wrote, gravity != 0. && step != Step::ZERO);
            }
        }
    }

    #[test]
    fn native_vectors_preserve_snapshot_pairs_and_zero_gravity_resets_carry() {
        let mut velocity: FixedVelocity =
            serde_json::from_str(r#"{"linear":[1.0,-2.0],"gravity":-1.0}"#).unwrap();
        let mut motion = FixedMotion::default();
        motion.integrate(&mut velocity, Step::TICK);
        assert_ne!(motion.gravity_carry(), 0);
        velocity.gravity = 0.0;
        let before = motion;
        motion.integrate(&mut velocity, Step::ZERO);
        assert_eq!(motion, before);
        motion.integrate(&mut velocity, Step::TICK);
        assert_eq!((motion.gravity_carry(), motion.vertical_rate()), (0, 0));
        let stored = serde_json::to_value(velocity).unwrap();
        assert_eq!(
            stored["linear"],
            serde_json::json!([1.0, velocity.linear.y])
        );
    }

    #[test]
    fn schedule_and_replay_agree_on_motion_gravity_clock_and_timers() {
        let mut plan = Schedule::new([0]).unwrap();
        plan.add_system(0, "physics", physics_tick).unwrap();
        let run = |scheduled| {
            let mut world = PhysicsWorld::default();
            let body = world.bodies.spawn((
                FixedMotion::default(),
                FixedVelocity::ballistic(Vec2::new(1.0, 2.0), -60.0),
            ));
            let timer = world.countdowns.spawn((FixedTimer::new(Step::SECOND),));
            let credit = world.clock.credit();
            step_physics(&mut world, 0);
            assert_eq!(world.clock.step(), 0);
            if scheduled {
                for _ in 0..60 {
                    plan.run(&mut world).unwrap();
                }
            } else {
                step_physics(&mut world, 60);
            }
            assert_eq!((world.clock.step(), world.clock.credit()), (60, credit));
            assert_eq!(
                world.countdowns.get(timer).unwrap().0.duration(),
                Step::ZERO
            );
            let (motion, velocity) = world.bodies.get(body).unwrap();
            assert_eq!(motion.position, point(Vec2::new(1.0, -28.5)));
            assert_eq!(motion.vertical_rate(), rate(-58.0));
            (*motion, *velocity)
        };
        assert_eq!(run(true), run(false));
    }
}
