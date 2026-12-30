//! Signed Q12.20 fixed-point coordinate conversion and saturating arithmetic.
//!
//! One world unit equals `ONE = 1 << 20 = 1,048,576`. World coordinates within
//! `±16` project losslessly to `f32` (`Transform`). Rates use wide `i64`
//! integers so high velocities (such as point-blank shots) never overflow.

use crate::{IVec2, Vec2};

pub use pipit_core::fixed::{ONE, lerp, mul, narrow, valid_carry};

const SCALE: f32 = ONE as f32;

/// Convert a world-space `f32` scalar into Q12.20 integer units.
#[inline]
pub fn raw(value: f32) -> i32 {
    (value * SCALE).round() as i32
}

/// Project a Q12.20 integer scalar back into world-space `f32`.
#[inline]
pub fn world(value: i32) -> f32 {
    value as f32 * (1.0 / SCALE)
}

/// Convert a 2D world-space vector into Q12.20 integer coordinates.
#[inline]
pub fn point(value: Vec2) -> IVec2 {
    IVec2::new(raw(value.x), raw(value.y))
}

/// Project Q12.20 integer coordinates back into world-space `Vec2`.
#[inline]
pub fn project(value: IVec2) -> Vec2 {
    Vec2::new(world(value.x), world(value.y))
}

/// Convert a world-space velocity or acceleration (`units / s`) into a wide Q12.20 rate.
#[inline]
pub fn rate(value: f32) -> i64 {
    (value * SCALE).round() as i64
}

/// Project a wide Q12.20 rate back into `f32`.
#[inline]
pub fn speed(value: i64) -> f32 {
    value as f32 * (1.0 / SCALE)
}

/// Scale a wide Q12.20 rate by an `f32` multiplier, preserving identity at `1.0`.
#[inline]
pub fn scaled(value: i64, factor: f32) -> i64 {
    if factor == 1.0 {
        value
    } else {
        ((i128::from(value) * i128::from(rate(factor))) / i128::from(ONE))
            .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }
}
