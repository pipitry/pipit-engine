//! Deterministic Q12.20 ECS motion state with signed remainder conservation.

use crate::{
    FixedTimer,
    fixed::{narrow, point, project, rate, speed},
    time::Step,
};
use crate::{IVec2, Vec2};

/// Authoritative Q12.20 integer position with signed per-axis and gravity integration carries.
///
/// External teleports, level spawns, or legacy save loads resynchronize from
/// `Transform` when the projected `f32` position differs from the stored Q12.20
/// coordinates. Serde field layout is preserved for save compatibility.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FixedMotion {
    pub position: IVec2,
    carry: IVec2,
    gravity: i32,
    #[serde(default)]
    vertical_rate: i64,
    // Keep the two scalar fields in their original positions, including for sequence codecs.
    lifetime: FixedTimer,
    age: FixedTimer,
}

impl FixedMotion {
    /// Construct motion state positioned at a world-space point with zeroed carries.
    #[inline]
    pub fn new(position: Vec2) -> Self {
        Self::from_raw(point(position))
    }

    /// Construct motion state positioned at raw Q12.20 coordinates with zeroed carries.
    #[inline]
    pub const fn from_raw(position: IVec2) -> Self {
        Self {
            position,
            carry: IVec2::ZERO,
            gravity: 0,
            vertical_rate: 0,
            lifetime: FixedTimer::new(Step::ZERO),
            age: FixedTimer::new(Step::ZERO),
        }
    }

    /// Validate deserialized invariants (non-negative timers and bounded integration carries).
    pub fn valid(&self) -> bool {
        self.lifetime.is_valid()
            && self.age.is_valid()
            && [self.carry.x, self.carry.y, self.gravity]
                .iter()
                .all(|&n| Step::valid_carry(n))
    }

    /// Current horizontal and vertical displacement remainders.
    #[inline]
    pub const fn carry(&self) -> IVec2 {
        self.carry
    }

    /// Current gravity acceleration integration remainder.
    #[inline]
    pub const fn gravity_carry(&self) -> i32 {
        self.gravity
    }

    /// Current wide Q12.20 vertical velocity tracked by [`Self::advance_y`].
    #[inline]
    pub const fn vertical_rate(&self) -> i64 {
        self.vertical_rate
    }

    /// Synchronize internal Q12.20 position with an external world position if it was moved externally.
    #[inline]
    pub fn start(&mut self, position: Vec2) -> IVec2 {
        let next = point(position);
        if next != self.position && project(self.position) != position {
            self.position = next;
            self.carry = IVec2::ZERO;
        }
        self.position
    }

    /// Integrate horizontal velocity over `step`, preserving signed remainder.
    #[inline]
    pub fn dx(&mut self, velocity: i64, step: Step) -> i32 {
        step.integrate(velocity, &mut self.carry.x)
    }

    /// Integrate vertical velocity over `step`, preserving signed remainder.
    #[inline]
    pub fn dy(&mut self, velocity: i64, step: Step) -> i32 {
        step.integrate(velocity, &mut self.carry.y)
    }

    /// Integrate horizontal velocity in wide `i64` before narrowing back to Q12.20 `i32`.
    #[inline]
    pub(crate) fn step_x(&mut self, velocity: i64, step: Step) {
        let dx = step.integrate_wide(velocity, &mut self.carry.x);
        self.position.x = narrow(i64::from(self.position.x).saturating_add(dx));
    }

    /// Integrate vertical velocity in wide `i64` before narrowing back to Q12.20 `i32`.
    #[inline]
    pub(crate) fn step_y(&mut self, velocity: i64, step: Step) {
        let dy = step.integrate_wide(velocity, &mut self.carry.y);
        self.position.y = narrow(i64::from(self.position.y).saturating_add(dy));
    }

    /// Integrate one step without projecting through a host transform.
    pub fn integrate(&mut self, velocity: &mut FixedVelocity, dt: Step) {
        self.integrate_tracked(velocity, dt);
    }

    // Keep the host's change-tracking guard intact until gravity requires a write.
    pub(crate) fn integrate_tracked(
        &mut self,
        mut velocity: impl std::ops::DerefMut<Target = FixedVelocity>,
        dt: Step,
    ) {
        if dt == Step::ZERO {
            return;
        }
        self.step_x(rate(velocity.linear.x), dt);
        let gravity = velocity.gravity;
        if gravity != 0.0 {
            self.advance_y(&mut velocity.linear.y, gravity, dt);
        } else {
            self.clear_gravity_state();
            self.step_y(rate(velocity.linear.y), dt);
        }
    }

    /// Clear gravity integration state without disturbing linear displacement carries.
    #[inline]
    pub(crate) fn clear_gravity_state(&mut self) {
        self.gravity = 0;
        self.vertical_rate = 0;
    }

    /// Integrate 2D Q12.20 velocities `[vx, vy]` over `step`, updating and returning `position`.
    #[inline]
    pub fn advance_2d(&mut self, velocity: [i64; 2], step: Step) -> IVec2 {
        self.step_x(velocity[0], step);
        self.step_y(velocity[1], step);
        self.position
    }

    /// Synchronize and return the cached remaining lifetime [`Step`].
    #[inline]
    pub fn lifetime(&mut self, seconds: f32) -> Step {
        self.lifetime.sync(seconds)
    }

    /// Synchronize and return the cached elapsed age [`Step`].
    #[inline]
    pub fn age(&mut self, seconds: f32) -> Step {
        self.age.sync(seconds)
    }

    /// Subtract `step` from the tracked lifetime and write back the projected `f32` seconds.
    #[inline]
    pub fn spend(&mut self, remaining: &mut f32, step: Step) {
        *remaining = self.lifetime.spend(step).as_secs();
    }

    /// Advance the tracked age by `step` and write back the projected `f32` seconds.
    #[inline]
    pub fn advance_age(&mut self, age: &mut f32, step: Step) {
        self.age.sync(*age);
        *age = self.age.advance(step).as_secs();
    }

    /// Move deterministically toward a Q12.20 `target` at wide `speed` over `step`,
    /// returning `true` when `target` is reached.
    #[inline]
    pub fn move_towards(&mut self, target: IVec2, speed: i64, step: Step) -> bool {
        let distance = self.dx(speed, step).max(0);
        let dx = i64::from(target.x) - i64::from(self.position.x);
        let dy = i64::from(target.y) - i64::from(self.position.y);
        if dx == 0 {
            self.position.y = self
                .position
                .y
                .saturating_add(dy.clamp(-i64::from(distance), i64::from(distance)) as i32);
        } else {
            let length = (dx
                .unsigned_abs()
                .pow(2)
                .saturating_add(dy.unsigned_abs().pow(2)))
            .isqrt() as i64;
            if length <= i64::from(distance) {
                self.position = target;
            } else {
                self.position.x = self
                    .position
                    .x
                    .saturating_add((dx * i64::from(distance) / length) as i32);
                self.position.y = self
                    .position
                    .y
                    .saturating_add((dy * i64::from(distance) / length) as i32);
            }
        }
        self.position == target
    }

    /// Clear the horizontal carry remainder (e.g. when stopping at a contact or wall).
    #[inline]
    pub fn stop_x(&mut self) {
        self.carry.x = 0;
    }

    /// Clear the vertical displacement and gravity carries and reset tracked vertical rate.
    #[inline]
    pub fn stop_y(&mut self) {
        self.carry.y = 0;
        self.gravity = 0;
        self.vertical_rate = 0;
    }

    /// Clear all displacement and gravity carries and reset tracked vertical rate.
    #[inline]
    pub fn stop(&mut self) {
        self.carry = IVec2::ZERO;
        self.gravity = 0;
        self.vertical_rate = 0;
    }

    /// Advance vertical velocity and position under constant acceleration with sub-float carry conservation.
    #[inline]
    pub fn advance_y(&mut self, velocity: &mut f32, acceleration: f32, step: Step) {
        if speed(self.vertical_rate) != *velocity {
            self.vertical_rate = rate(*velocity);
            self.gravity = 0;
        }
        let dv = step.integrate_wide(rate(acceleration), &mut self.gravity);
        self.vertical_rate = self.vertical_rate.saturating_add(dv);
        *velocity = speed(self.vertical_rate);
        self.step_y(self.vertical_rate, step);
    }
}

/// Optional 2D velocity and gravity component integrated by both fixed-step hosts.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FixedVelocity {
    pub linear: Vec2,
    pub gravity: f32,
}

impl FixedVelocity {
    /// Constant 2D linear velocity with zero gravity.
    #[inline]
    pub const fn linear(linear: Vec2) -> Self {
        Self {
            linear,
            gravity: 0.0,
        }
    }

    /// 2D linear velocity with vertical acceleration (`units / s²`).
    #[inline]
    pub const fn ballistic(linear: Vec2, gravity: f32) -> Self {
        Self { linear, gravity }
    }
}
