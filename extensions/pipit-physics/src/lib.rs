//! Deterministic Q12.20 fixed-point 2D motion, swept AABB collision, and
//! fixed-timestep ECS primitives for Pipit.
//!
//! All core arithmetic and clipping primitives delegate to the zero-dependency,
//! Kani-verified [`pipit_core::fixed`] and [`pipit_core::clock`] modules.
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod collision;
pub mod fixed;
pub mod headless;
pub mod math;
pub mod motion;

pub mod time;
mod timer;

pub use collision::{
    Bounds, Fraction, Hitbox, Segment, SweepHit, first_sweep_hit, first_sweep_hit_ordered,
    iter_overlaps, overlaps, segment_fraction, segment_hit, sweep_distance,
};

pub use fixed::{
    ONE, lerp, mul, narrow, point, project, rate, raw, scaled, speed, valid_carry, world,
};
pub use headless::{PhysicsHost, PhysicsWorld, physics_tick, step_physics};

pub use math::{IVec2, Rect, Vec2};
pub use motion::{FixedMotion, FixedVelocity};

pub use time::{
    FixedClock, HZ, INITIAL_CREDIT, MAX_STEPS, SECOND, SUBSTEPS, SUBSTEPS_PER_SECOND, Step,
    elapsed, substeps, ticks_for,
};

pub use timer::FixedTimer;

/// Common ECS components, resources, and collision primitives for fixed-point 2D physics.
pub mod prelude {
    pub use crate::{
        Bounds, FixedClock, FixedMotion, FixedTimer, FixedVelocity, Fraction, Hitbox, PhysicsWorld,
        Segment, Step, SweepHit, physics_tick, step_physics,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_motion_and_saved_remainders_have_no_per_step_drift() {
        let mut motion = FixedMotion::default();
        let dt = Step::seconds(1.0 / 60.0);
        for v in [1, -1, 163, -163, 262_144, -262_144] {
            let begin = motion.position.x;
            for tick in 0..600 {
                if tick == 31 {
                    motion = serde_json::from_slice(&serde_json::to_vec(&motion).unwrap()).unwrap();
                }
                let dx = motion.dx(v, dt);
                motion.position.x += dx;
            }
            assert_eq!(motion.position.x - begin, v as i32 * 10);
            assert_eq!(motion.carry().x, 0);
        }
    }

    #[test]
    fn high_velocity_retains_sub_float_gravity_across_steps_and_save() {
        let mut motion = FixedMotion::default();
        let mut vy = 32.0;
        let dt = Step::seconds(1.0 / 60.0);
        for i in 0..60 {
            motion.advance_y(&mut vy, -world(60), dt);
            if i == 28 {
                motion = serde_json::from_slice(&serde_json::to_vec(&motion).unwrap()).unwrap();
            }
        }
        assert_eq!(motion.vertical_rate(), rate(32.0) - 60);
        assert_eq!(motion.gravity_carry(), 0);
        assert_eq!(motion.position.y, raw(32.0) - 31);
    }

    #[test]
    fn legacy_fixed_motion_without_vertical_rate_deserializes() {
        let legacy = r#"{"position":[1048576,0],"carry":[12,-7],"gravity":5,"lifetime":60000000,"age":1000000}"#;
        let restored: FixedMotion = serde_json::from_str(legacy).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.position, IVec2::new(ONE, 0));
        assert_eq!(restored.carry(), IVec2::new(12, -7));
        assert_eq!(restored.gravity_carry(), 5);
        assert_eq!(restored.vertical_rate(), 0);
        let serialized = serde_json::to_value(restored).unwrap();
        assert_eq!(
            serialized,
            serde_json::json!({
                "position": [1048576, 0],
                "carry": [12, -7],
                "gravity": 5,
                "vertical_rate": 0,
                "lifetime": 60000000,
                "age": 1000000
            })
        );
    }

    #[test]
    fn segment_clipping_keeps_contacts_inclusive_and_uses_exact_order() {
        let bounds = Bounds::centered(IVec2::splat(10), IVec2::splat(2));
        let clip = |x, y, xx, yy, radius| {
            Segment {
                start: IVec2::new(x, y),
                end: IVec2::new(xx, yy),
                radius,
            }
            .clip(bounds)
        };
        assert_eq!(clip(0, 7, 14, 7, 1).unwrap().value(), 0.5);
        assert_eq!(clip(14, 12, 10, 12, 0).unwrap().value(), 0.5);
        assert_eq!(clip(8, 8, 8, 8, 0).unwrap().value(), 0.0);
        assert!(clip(0, 6, 14, 6, 1).is_none());
        assert!(clip(0, 0, 7, 7, 0).is_none());
        assert!(
            clip(0, 0, 16, 16, 0)
                .unwrap()
                .compare(clip(0, 0, 16, 15, 0).unwrap())
                .is_lt()
        );
        let extremes = Segment {
            start: IVec2::splat(i32::MIN),
            end: IVec2::splat(i32::MAX),
            radius: 0,
        };
        let hit = extremes.clip(bounds).unwrap();
        assert_eq!(extremes.surface(bounds, hit), project(bounds.min));
        assert!(
            Fraction::new(u32::MAX - 2, u32::MAX - 1)
                .unwrap()
                .compare(Fraction::new(u32::MAX - 1, u32::MAX).unwrap())
                .is_lt()
        );
        assert_eq!(Fraction::new(1, 2), Fraction::new(2, 4));
        assert!(serde_json::from_str::<Fraction>(r#"{"num":2,"den":1}"#).is_err());
        assert!(serde_json::from_str::<Fraction>(r#"{"num":0,"den":0}"#).is_err());
    }

    #[test]
    fn quantization_does_not_expand_a_near_miss_by_five_millionths() {
        let hit = Hitbox::centered(Vec2::splat(0.2));
        let shot = Segment::new(Vec2::ZERO, Vec2::X, 0.1);
        assert!(shot.clip(Bounds::at(Vec2::X * 1.300005, &hit)).is_none());
        assert!(shot.clip(Bounds::at(Vec2::X * 1.3, &hit)).is_some());
    }

    #[test]
    fn sweep_distance_overlaps_and_generic_queries_are_deterministic() {
        let box_a = Hitbox::new(Vec2::new(0.0, 0.5), Vec2::new(0.25, 0.5));
        assert_eq!(
            sweep_distance(Vec2::new(0.0, 0.5), 5.0, Vec2::new(3.0, 0.0), &box_a, 0.1),
            Some(2.65)
        );
        let negative_box = Hitbox::centered(Vec2::splat(-0.5));
        assert_eq!(
            sweep_distance(Vec2::ZERO, 5.0, Vec2::new(3.0, 0.0), &negative_box, 0.25),
            Some(2.75)
        );
        assert!(overlaps(Vec2::ZERO, &box_a, Vec2::new(0.5, 0.0), &box_a));
        assert!(!overlaps(Vec2::ZERO, &box_a, Vec2::new(0.51, 0.0), &box_a));

        let seg = Segment::new(Vec2::ZERO, Vec2::new(10.0, 0.0), 0.1);
        let hit = first_sweep_hit(
            seg,
            [
                (
                    "far",
                    Bounds::rect(Rect::from_center_size(Vec2::new(6.0, 0.0), Vec2::ONE)),
                ),
                (
                    "near",
                    Bounds::rect(Rect::from_center_size(Vec2::new(3.0, 0.0), Vec2::ONE)),
                ),
            ],
        )
        .unwrap();
        assert_eq!(hit.target, "near");
        assert!((hit.point.x - 2.5).abs() < 1e-4);
    }

    #[test]
    fn step_arithmetic_guards_overflow_panics_and_negatives() {
        let max_step = Step::from_substeps(i64::MAX);
        assert_eq!(max_step.ratio(2, 2), max_step);
        assert_eq!(Step::from_substeps(1).ratio(i64::MIN, -1), max_step);
        assert_eq!(Step::from_substeps(100).ratio(-1, 2), Step::ZERO);
        assert_eq!(Step::from_substeps(100).ratio(1, 0), Step::ZERO);
        assert_eq!(
            Step::from_substeps(100).ratio(-1, -2),
            Step::from_substeps(50)
        );
        assert!(Step::from_substeps(100).ratio(-1, 2).is_valid());
        assert!(Step::from_substeps(1).ratio(i64::MIN, -1).is_valid());

        assert_eq!(Step::from_substeps(1 << 62).fraction(max_step), ONE / 2);
        assert_eq!(Step::ZERO.fraction(Step::ZERO), ONE);
        assert_eq!(Step::from_substeps(5).fraction(Step::ZERO), ONE);

        let negative: Step = serde_json::from_str("-5").unwrap();
        let min_step: Step = serde_json::from_str(&i64::MIN.to_string()).unwrap();
        assert!(!negative.is_valid());
        assert_eq!(negative.fraction(Step::SECOND), 0);
        assert_eq!(negative.fraction(Step::ZERO), ONE);
        assert_eq!(Step::SECOND.fraction(negative), ONE);
        assert_eq!(negative.ratio(-1, 1), Step::ZERO);
        assert_eq!(Step::from_substeps(10).remaining(min_step), max_step);
        assert_eq!(negative.remaining(Step::SECOND), Step::ZERO);

        let big = i64::MAX / 2;
        assert_eq!(Step::for_distance(big, big), Step::SECOND);
        assert_eq!(Step::for_distance(-10, 5), Step::ZERO);
        assert_eq!(Step::for_distance(10, 0), Step::ZERO);
        assert_eq!(
            Step::from_substeps(big).velocity(big),
            i64::from(SUBSTEPS_PER_SECOND)
        );
        assert_eq!(Step::SECOND.travel(big), big);
        assert_eq!(scaled(big, 0.5), big / 2);
    }

    #[test]
    fn advance_2d_preserves_full_q12_20_span() {
        let start = Vec2::new(-1500.0, 0.0);
        let goal = point(Vec2::new(1500.0, 0.0));
        let mut full = FixedMotion::new(start);
        assert_eq!(full.advance_2d([rate(3000.0), 0], Step::SECOND), goal);

        let mut halves = FixedMotion::new(start);
        let half = Step::SECOND.ratio(1, 2);
        halves.advance_2d([rate(3000.0), 0], half);
        halves.advance_2d([rate(3000.0), 0], half);
        assert_eq!(full, halves);
    }
}
