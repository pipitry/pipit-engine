//! Substep-precision durations ([`Step`]) and deterministic fixed-step clock ([`FixedClock`]).

use crate::{
    collision::Fraction,
    fixed::{ONE, narrow},
};

use std::time::Duration;

pub use pipit_core::clock::{
    HZ, INITIAL_CREDIT, MAX_STEPS, SECOND, SUBSTEPS, SUBSTEPS_PER_SECOND, elapsed, substeps,
    ticks_for,
};

const TICKS_PER_SECOND: i64 = SUBSTEPS_PER_SECOND as i64;

/// Exact integer substep duration where `1 / 60 s = 1,000,000` substeps.
///
/// Milliseconds, 50 ms windows, 60 Hz ticks, and partial tail substeps after a
/// collision can all be represented without floating-point drift.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct Step(i64);

impl Step {
    /// Zero duration.
    pub const ZERO: Self = Self(0);
    /// Exactly one 60 Hz simulation tick (`1,000,000` substeps).
    pub const TICK: Self = Self(SUBSTEPS as i64);
    /// Exactly one simulated second (`60,000,000` substeps).
    pub const SECOND: Self = Self(TICKS_PER_SECOND);

    /// Construct a non-negative `Step` directly from integer substeps.
    #[inline]
    pub const fn from_substeps(value: i64) -> Self {
        if value < 0 { Self(0) } else { Self(value) }
    }

    /// Raw integer substep count.
    #[inline]
    pub const fn substeps(self) -> i64 {
        self.0
    }

    /// Whether the stored substep count is non-negative (valid for deserialized snapshots).
    #[inline]
    pub const fn is_valid(self) -> bool {
        self.0 >= 0
    }

    /// Quantize a floating-point duration in seconds into integer substeps.
    #[inline]
    pub fn seconds(value: f32) -> Self {
        Self(substeps(value).min(i64::MAX as u64) as i64)
    }

    /// Convert back to floating-point seconds.
    #[inline]
    pub fn as_secs(self) -> f32 {
        (self.0 as f64 * (1.0 / f64::from(SUBSTEPS_PER_SECOND))) as f32
    }

    /// Saturating subtraction `max(self - used, 0)`.
    #[inline]
    pub fn remaining(self, used: Self) -> Self {
        Self(self.0.saturating_sub(used.0).max(0))
    }

    /// Saturating addition of two substep durations.
    #[inline]
    pub fn plus(self, step: Self) -> Self {
        Self(self.0.saturating_add(step.0).max(0))
    }

    /// Time required to cover a non-negative Q12.20 `distance` at a positive `speed`.
    #[inline]
    pub fn for_distance(distance: i64, speed: i64) -> Self {
        if distance <= 0 || speed <= 0 {
            return Self::ZERO;
        }
        let ticks = (i128::from(distance) * i128::from(TICKS_PER_SECOND)) / i128::from(speed);
        Self(ticks.min(i128::from(i64::MAX)) as i64)
    }

    /// Scale this duration by an exact integer ratio `numerator / denominator`.
    #[inline]
    pub fn ratio(self, numerator: i64, denominator: i64) -> Self {
        if self.0 <= 0 || denominator == 0 {
            return Self::ZERO;
        }
        let scaled = (i128::from(self.0) * i128::from(numerator)) / i128::from(denominator);
        if scaled <= 0 {
            Self::ZERO
        } else {
            Self(scaled.min(i128::from(i64::MAX)) as i64)
        }
    }

    /// Wide Q12.20 velocity needed to cover `distance` over this duration.
    #[inline]
    pub fn velocity(self, distance: i64) -> i64 {
        let rate =
            (i128::from(distance) * i128::from(TICKS_PER_SECOND)) / i128::from(self.0.max(1));
        rate.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }

    /// Wide Q12.20 displacement covered at `speed` over this duration without carry.
    #[inline]
    pub fn travel(self, speed: i64) -> i64 {
        if self.0 <= 0 {
            return 0;
        }
        let distance = (i128::from(speed) * i128::from(self.0)) / i128::from(TICKS_PER_SECOND);
        distance.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }

    /// Remaining duration after a rational collision fraction `hit` in `[0, 1]`.
    #[inline]
    pub fn after(self, hit: Fraction) -> Self {
        Self(pipit_core::fixed::remaining_after(
            self.0,
            hit.num(),
            hit.den(),
        ))
    }

    /// Progress ratio `self / duration` expressed in Q12.20 (`0..=ONE`).
    #[inline]
    pub fn fraction(self, duration: Self) -> i32 {
        if duration.0 <= 0 || self >= duration {
            return ONE;
        }
        if self.0 <= 0 {
            return 0;
        }
        ((self.0 as u128 * ONE as u128) / duration.0 as u128) as i32
    }

    /// Integrate `speed` over this step with signed remainder conservation, narrowed to `i32`.
    #[inline]
    pub fn integrate(self, speed: i64, remainder: &mut i32) -> i32 {
        narrow(self.integrate_wide(speed, remainder))
    }

    /// Integrate `speed` over this step with signed remainder conservation in wide `i64`.
    #[inline]
    pub fn integrate_wide(self, speed: i64, remainder: &mut i32) -> i64 {
        pipit_core::fixed::integrate(speed, self.0, remainder)
    }

    /// Whether a signed carry remainder is within the valid `(-SUBSTEPS_PER_SECOND, SUBSTEPS_PER_SECOND)` range.
    #[inline]
    pub fn valid_carry(remainder: i32) -> bool {
        pipit_core::fixed::valid_carry(remainder)
    }
}

/// Deterministic 60 Hz fixed-timestep clock accumulator.
///
/// `credit` stores nanoseconds multiplied by [`HZ`]. Its default bias
/// ([`INITIAL_CREDIT`]) matches `Duration` rounding of `1/60 s`, preserving
/// exact 50 ms / 1 s boundaries across arbitrary host frame rates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FixedClock {
    step: u64,
    credit: u64,
}

impl Default for FixedClock {
    fn default() -> Self {
        Self {
            step: 0,
            credit: INITIAL_CREDIT,
        }
    }
}

impl FixedClock {
    /// Total completed simulation steps.
    #[inline]
    pub const fn step(&self) -> u64 {
        self.step
    }

    /// Raw accumulated tick-scaled nanosecond credit.
    #[inline]
    pub const fn credit(&self) -> u64 {
        self.credit
    }

    /// Presentation interpolation alpha in `[0.0, 1.0]` between the last two settled steps.
    /// Clamps at `1.0` when lagging so presentation never extrapolates into the future.
    #[inline]
    pub fn fraction(&self) -> f32 {
        self.credit.min(SECOND) as f32 / SECOND as f32
    }

    /// Whether this clock is within valid deserialized snapshot bounds.
    #[inline]
    pub fn valid(&self) -> bool {
        self.step <= u64::from(u32::MAX) * u64::from(HZ)
            && self.credit < SECOND * u64::from(HZ) * 3600
    }

    /// Accumulate a host frame delta and return the bounded number of simulation steps to run.
    #[inline]
    pub fn accumulate(&mut self, delta: Duration) -> u64 {
        let ns = u64::try_from(delta.as_nanos()).unwrap_or(u64::MAX);
        pipit_core::clock::accumulate(&mut self.credit, ns)
    }

    /// Discard leftover sub-step credit (e.g. when pausing or ending a session).
    #[inline]
    pub fn discard_backlog(&mut self) {
        self.credit = INITIAL_CREDIT;
    }

    /// Consume one accumulated step, incrementing [`Self::step`].
    #[inline]
    pub fn consume(&mut self) -> bool {
        let Some(next) = pipit_core::clock::consume(self.credit) else {
            return false;
        };
        self.credit = next;
        self.step += 1;
        true
    }

    /// Advance the step counter by one fixed tick without altering accumulated frame credit.
    #[inline]
    pub(crate) fn advance_step(&mut self) {
        self.step += 1;
    }

    /// Accumulate `delta` and invoke `step` for each due simulation tick.
    /// Returning `false` from `step` stops catch-up early and discards leftover credit.
    pub fn run_frame(&mut self, delta: Duration, step: impl FnMut(Self) -> bool) {
        let steps = self.accumulate(delta);
        self.run_steps(steps, step);
    }

    /// Run `steps` previously accumulated ticks, stopping early if `step` returns `false`.
    pub fn run_steps(&mut self, steps: u64, mut step: impl FnMut(Self) -> bool) {
        for _ in 0..steps {
            let consumed = self.consume();
            debug_assert!(consumed, "accumulated step must be consumable");
            if !consumed {
                break;
            }
            if !step(*self) {
                self.discard_backlog();
                break;
            }
        }
    }
}
