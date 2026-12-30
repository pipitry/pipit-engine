//! Signed Q12.20 fixed-point arithmetic, carry-conserving integration, and rational swept contacts.

/// Q12.20 fixed-point unit (`1 << 20 = 1,048,576`).
pub const ONE: i32 = 1 << 20;
const SECOND: i64 = crate::clock::SUBSTEPS_PER_SECOND as i64;

/// Clamp a wide fixed-point integer into signed 32-bit range.
#[inline]
pub fn narrow(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Saturating Q12.20 multiplication.
#[inline]
pub fn mul(a: i32, b: i32) -> i32 {
    narrow(i64::from(a) * i64::from(b) / i64::from(ONE))
}

/// Deterministic Q12.20 linear interpolation with saturating narrowing.
#[inline]
pub fn lerp(start: i32, end: i32, t: i32) -> i32 {
    let distance = i64::from(end) - i64::from(start);
    narrow(i64::from(start) + distance * i64::from(t) / i64::from(ONE))
}

/// Whether a signed integration carry is strictly bounded by one second of substeps.
#[inline]
pub const fn valid_carry(remainder: i32) -> bool {
    (remainder as i64).abs() < SECOND
}

/// Integrate `speed * ticks` with signed remainder conservation, returning the whole displacement.
#[inline]
pub fn integrate(speed: i64, ticks: i64, remainder: &mut i32) -> i64 {
    let total = speed
        .saturating_mul(ticks)
        .saturating_add(i64::from(*remainder));
    split(total, remainder)
}

#[inline]
fn split(total: i64, remainder: &mut i32) -> i64 {
    *remainder = narrow_residual(total % SECOND);
    total / SECOND
}

// Rust % returns the signed residual of truncating division, strictly smaller
// in magnitude than the divisor. This makes narrowing lossless for all i64 totals.
#[inline]
fn narrow_residual(residual: i64) -> i32 {
    const {
        assert!(SECOND > 0 && SECOND <= i32::MAX as i64);
    };
    residual as i32
}

/// Exact comparison of two non-negative rational fractions `(num, den)` with `den > 0`.
#[inline]
pub fn compare(a: (u32, u32), b: (u32, u32)) -> core::cmp::Ordering {
    (u64::from(a.0) * u64::from(b.1)).cmp(&(u64::from(b.0) * u64::from(a.1)))
}

/// Exact rational crossing time along a 1D segment from `start` to `end` through `edge`.
#[inline]
pub fn crossing(start: i32, end: i32, edge: i32) -> Option<(u32, u32)> {
    (start != end && (start.min(end)..=start.max(end)).contains(&edge))
        .then(|| (start.abs_diff(edge), start.abs_diff(end)))
}

/// Exact integer interpolation between `start` and `end` at rational fraction `num / den`.
#[inline]
pub fn interpolate(start: i32, end: i32, num: u32, den: u32) -> i32 {
    if den == 0 || num == 0 {
        return start;
    }
    if num >= den {
        return end;
    }
    let d = u64::from(start.abs_diff(end)) * u64::from(num) / u64::from(den);
    let value = if start <= end {
        i64::from(start) + d as i64
    } else {
        i64::from(start) - d as i64
    };
    value as i32
}

/// Remaining substeps after a rational hit `num / den` in `[0, 1]`.
/// Splits quotient and remainder so full `i64` durations avoid 128-bit division.
#[inline]
pub fn remaining_after(ticks: i64, num: u32, den: u32) -> i64 {
    if ticks <= 0 || den == 0 || num >= den {
        return 0;
    }
    if num == 0 {
        return ticks;
    }
    let n = u64::from(den - num);
    let d = u64::from(den);
    let t = ticks as u64;
    ((t / d) * n + (t % d) * n / d) as i64
}

/// Swept 2D integer segment expanded by a non-negative Minkowski radius.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: [i32; 2],
    pub end: [i32; 2],
    pub radius: i32,
}

impl Segment {
    /// Clip this swept segment against an inclusive integer AABB `[lo, hi]`, returning
    /// the exact earliest rational contact fraction `(num, den)` in `[0, 1]`.
    #[inline]
    pub fn clip(self, lo: [i32; 2], hi: [i32; 2]) -> Option<(u32, u32)> {
        let mut enter = (0, 1);
        let mut exit = (1, 1);
        for axis in 0..2 {
            let start = self.start[axis];
            let end = self.end[axis];
            let min = lo[axis].saturating_sub(self.radius);
            let max = hi[axis].saturating_add(self.radius);
            if start.max(end) < min || start.min(end) > max {
                return None;
            }
            let den = start.abs_diff(end);
            if den == 0 {
                continue;
            }
            let (first, last) = if start < end {
                (min.max(start), max.min(end))
            } else {
                (max.min(start), min.max(end))
            };
            let a = (start.abs_diff(first), den);
            let b = (start.abs_diff(last), den);
            if compare(a, enter).is_gt() {
                enter = a;
            }
            if compare(b, exit).is_lt() {
                exit = b;
            }
            if compare(enter, exit).is_gt() {
                return None;
            }
        }
        (enter.0 <= enter.1).then_some(enter)
    }
}

#[cfg(kani)]
#[kani::proof]
fn carry_conservation() {
    let speed = i64::from(kani::any::<i16>()) * 1_000;
    let ticks = i64::from(kani::any::<i8>());
    let mut r = i32::from(kani::any::<i16>());
    let initial = r;
    let distance = integrate(speed, ticks, &mut r);
    let expected = speed
        .saturating_mul(ticks)
        .saturating_add(i64::from(initial));
    assert_eq!(distance * SECOND + i64::from(r), expected);
    assert!(valid_carry(r));

    let (ext_speed, ext_ticks): (i64, i64) = match kani::any::<u8>() & 3 {
        0 => (i64::MAX, 2),
        1 => (i64::MIN, 2),
        2 => (i64::MAX, i64::MIN),
        _ => (i64::MIN, i64::MIN),
    };
    let mut ext_r: i32 = match kani::any::<u8>() & 3 {
        0 => 0,
        1 => 1,
        2 => -1,
        _ => i32::MIN,
    };
    let ext_initial = ext_r;
    let ext_distance = integrate(ext_speed, ext_ticks, &mut ext_r);
    let ext_expected = ext_speed
        .saturating_mul(ext_ticks)
        .saturating_add(i64::from(ext_initial));
    assert_eq!(ext_distance * SECOND + i64::from(ext_r), ext_expected);
    assert!(valid_carry(ext_r));

    kani::cover!(r < 0);
    kani::cover!(distance > 0 && r > 0);
    kani::cover!(ext_expected == i64::MAX);
    kani::cover!(ext_expected == i64::MIN);
}

#[cfg(kani)]
#[kani::proof]
// CBMC runs external Z3 for this full-width proof. Ensure z3 is on PATH.
#[kani::solver(z3)]
fn split_full_width_extremes() {
    let speed: i64 = kani::any();
    let ticks: i64 = kani::any();
    let mut r: i32 = kani::any();
    let _ = integrate(speed, ticks, &mut r);

    let total: i64 = kani::any();
    let mut split_r: i32 = kani::any();
    let d = split(total, &mut split_r);
    // Check the exact quotient/remainder pair for all signed inputs. Verify
    // the conversion separately for the entire codomain of Rust's % operator.
    assert_eq!(d, total / SECOND);
    assert_eq!(split_r, (total % SECOND) as i32);
    assert!(valid_carry(split_r));
    let residual: i64 = kani::any();
    if (-SECOND < residual) && (residual < SECOND) {
        assert_eq!(i64::from(narrow_residual(residual)), residual);
    }
    kani::cover!(split_r < 0);
    kani::cover!(total == i64::MAX);
    kani::cover!(total == i64::MIN);
    kani::cover!(residual == 1 - SECOND);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(3)]
fn contact_fraction() {
    let segment = Segment {
        start: kani::any(),
        end: kani::any(),
        radius: kani::any::<i32>().max(0),
    };
    let a: [i32; 2] = kani::any();
    let b: [i32; 2] = kani::any();
    let hit = segment.clip(
        [a[0].min(b[0]), a[1].min(b[1])],
        [a[0].max(b[0]), a[1].max(b[1])],
    );
    if let Some((n, d)) = hit {
        assert!(d > 0 && n <= d);
    }
    kani::cover!(hit.is_none());
    kani::cover!(
        hit.is_some() && segment.start[0] == segment.end[0] && segment.start[1] == segment.end[1]
    );
    kani::cover!(hit.is_some_and(|(n, d)| n > 0 && n < d));
}

#[cfg(kani)]
#[kani::proof]
fn crossing_and_compare_order() {
    let start: i32 = kani::any();
    let end: i32 = kani::any();
    let edge: i32 = kani::any();
    let cross = crossing(start, end, edge);
    if let Some((n, d)) = cross {
        assert!(d > 0 && n <= d);
        assert_eq!(n == 0, edge == start);
        assert_eq!(n == d, edge == end);
        assert_eq!(compare((n, d), (n, d)), core::cmp::Ordering::Equal);
        assert!(compare((n, d), (0, 1)).is_ge());
        assert!(compare((n, d), (1, 1)).is_le());
        assert_eq!(compare((0, 1), (n, d)), compare((n, d), (0, 1)).reverse());
        assert_eq!(compare((1, 1), (n, d)), compare((n, d), (1, 1)).reverse());
    } else {
        assert!(start == end || edge < start.min(end) || edge > start.max(end));
    }
    kani::cover!(cross.is_none());
    kani::cover!(cross.is_some_and(|(n, d)| n > 0 && n < d));
    kani::cover!(start > end && cross.is_some());
}

#[cfg(kani)]
fn div_one_trunc(value: i64) -> i64 {
    if value >= 0 {
        value >> 20
    } else {
        -((-value) >> 20)
    }
}

#[cfg(kani)]
const HALF_DEN: u32 = u32::MAX / 2;

#[cfg(kani)]
const HALF_TICKS: i64 = i64::MAX / 2;

#[cfg(kani)]
#[kani::proof]
fn rational_interpolation_full_width_safety() {
    let start: i32 = kani::any();
    let end: i32 = kani::any();
    let num: u32 = kani::any();
    let den: u32 = kani::any();

    // Full-width unconstrained call: verifies no panic, no arithmetic overflow,
    // and no division by zero across i32 x i32 x u32 x u32, plus exact endpoints.
    let out = interpolate(start, end, num, den);
    if den == 0 || num == 0 {
        assert_eq!(out, start);
    } else if num >= den {
        assert_eq!(out, end);
    }

    let interior = num > 0 && num < den;
    kani::cover!(den > HALF_DEN && interior && start < end);
    kani::cover!(den > HALF_DEN && interior && start > end);
    kani::cover!(den > 0 && num > den);
    kani::cover!(den == 0 && start != end);
}

#[cfg(kani)]
#[kani::proof]
fn rational_interpolation_unit_num_bounds() {
    let start: i32 = kani::any();
    let end: i32 = kani::any();
    let den: u32 = kani::any();

    // 1D full-width bound: fixed unit numerator (num = 1) with full-width start, end, and den.
    let unit = interpolate(start, end, 1, den);
    assert!(unit >= start.min(end) && unit <= start.max(end));
    if den > 1 && start < end {
        assert!(unit >= start && unit < end);
    } else if den > 1 && start > end {
        assert!(unit <= start && unit > end);
    }

    kani::cover!(den > HALF_DEN && start < end);
    kani::cover!(den > 1 && start < end && unit > start && unit < end);
    kani::cover!(den > 1 && start > end && unit < start && unit > end);
}

#[cfg(kani)]
#[kani::proof]
fn rational_interpolation_fixed_span_bounds() {
    let num: u32 = kani::any();
    let den: u32 = kani::any();
    let (start, end) = match kani::any::<u8>() & 7 {
        0 => (0, 1),
        1 => (1, 0),
        2 => (0, 2),
        3 => (2, 0),
        4 | 6 => (i32::MIN, 0),
        _ => (0, i32::MIN),
    };

    // 1D full-width bounds: representative spans (1, 2, 1 << 31) with full-width num/den.
    let out = interpolate(start, end, num, den);
    assert!(out >= start.min(end) && out <= start.max(end));
    let interior = num > 0 && num < den;
    if interior {
        if start < end {
            assert!(out >= start && out < end);
        } else {
            assert!(out <= start && out > end);
        }
    }

    kani::cover!(den > HALF_DEN && interior && start == i32::MIN && end == 0);
    kani::cover!(den > HALF_DEN && interior && start == 0 && end == i32::MIN);
    kani::cover!(den > HALF_DEN && interior && start == 0 && end == 2 && out == 1);
    kani::cover!(den > 0 && num > den);
}

#[cfg(kani)]
#[kani::proof]
fn rational_interpolation_bounds() {
    let start: i32 = kani::any();
    let end: i32 = kani::any();
    let raw_den = kani::any::<u32>().max(1);
    let raw_num: u32 = kani::any();

    assert_eq!(interpolate(start, end, 0, raw_den), start);
    assert_eq!(interpolate(start, end, raw_den, raw_den), end);
    assert_eq!(interpolate(start, end, raw_num, 0), start);

    let den = u32::from(kani::any::<u8>() & 31) + 2;
    let num = u32::from(kani::any::<u8>() & 31) + 1;
    let interior = num < den;
    let mid = interpolate(start, end, num, den);
    if interior {
        assert!(mid >= start.min(end) && mid <= start.max(end));
        if start < end {
            assert!(mid >= start && mid < end);
        } else if start > end {
            assert!(mid <= start && mid > end);
        } else {
            assert_eq!(mid, start);
        }
    }

    assert_eq!(interpolate(i32::MIN, i32::MAX, 1, u32::MAX), i32::MIN + 1);
    assert_eq!(
        interpolate(i32::MAX, i32::MIN, u32::MAX - 1, u32::MAX),
        i32::MIN + 1
    );

    kani::cover!(interior && start < end && mid > start && mid < end);
    kani::cover!(interior && start > end && mid < start && mid > end);
    kani::cover!(interior && start == i32::MIN && end == i32::MAX);
    kani::cover!(interior && start == i32::MAX && end == i32::MIN);
}

#[cfg(kani)]
#[kani::proof]
fn rational_remaining_after_full_width_safety() {
    let ticks: i64 = kani::any();
    let num: u32 = kani::any();
    let den: u32 = kani::any();

    // Full-width unconstrained call: verifies no panic, no arithmetic overflow,
    // and no division by zero across i64 x u32 x u32, plus exact endpoints.
    let out = remaining_after(ticks, num, den);
    if ticks <= 0 || den == 0 || num >= den {
        assert_eq!(out, 0);
    } else if num == 0 {
        assert_eq!(out, ticks);
    }

    kani::cover!(ticks > HALF_TICKS && den > HALF_DEN && num > 0 && num < den);
    kani::cover!(ticks > 0 && den > 0 && num > den);
    kani::cover!(ticks <= 0 && den > 0 && num > 0 && num < den);
    kani::cover!(ticks > HALF_TICKS && den > HALF_DEN && num == 0);
}

#[cfg(kani)]
#[kani::proof]
fn rational_remaining_after() {
    let raw_ticks: i64 = kani::any();
    let raw_den = kani::any::<u32>().max(1);
    let raw_num: u32 = kani::any();
    assert_eq!(remaining_after(raw_ticks, 0, raw_den), raw_ticks.max(0));
    assert_eq!(remaining_after(raw_ticks, raw_den, raw_den), 0);
    assert_eq!(remaining_after(raw_ticks, raw_num, 0), 0);
    assert_eq!(remaining_after(raw_ticks.min(0), raw_num, raw_den), 0);

    let ticks = i64::from(kani::any::<u16>() & 0x0FFF) + 1;
    let den = u32::from(kani::any::<u8>() & 7) + 2;
    let num = u32::from(kani::any::<u8>() & 7) + 1;
    let interior = num < den;
    let rem = remaining_after(ticks, num, den);
    if interior {
        let expected = ((ticks as u64 * u64::from(den - num)) / u64::from(den)) as i64;
        assert_eq!(rem, expected);
        assert!(rem >= 0 && rem <= ticks);
    }

    let ext_ticks: i64 = match kani::any::<u8>() & 3 {
        0 => i64::from(crate::clock::SUBSTEPS),
        1 => SECOND,
        2 => i64::MAX - 1,
        _ => i64::MAX,
    };
    let (ext_num, ext_den): (u32, u32) = match kani::any::<u8>() & 3 {
        0 => (1, 2),
        1 => (2, 3),
        2 => (1, u32::MAX),
        _ => (u32::MAX - 1, u32::MAX),
    };
    let ext_rem = remaining_after(ext_ticks, ext_num, ext_den);
    assert!(ext_rem >= 0 && ext_rem <= ext_ticks);
    let wide_num = u128::from(ext_ticks as u64) * u128::from(ext_den - ext_num);
    let wide_den = u128::from(ext_den);
    let prod = u128::from(ext_rem as u64) * wide_den;
    assert!(prod <= wide_num && wide_num - prod < wide_den);

    kani::cover!(interior && rem > 0 && rem < ticks);
    kani::cover!(ext_ticks == i64::MAX && ext_den == u32::MAX && ext_rem > 0);
    kani::cover!(raw_ticks < 0);
    kani::cover!(raw_ticks == i64::MAX);
}

#[cfg(kani)]
#[kani::proof]
fn q12_20_mul_bounds() {
    let wide: i64 = kani::any();
    let narrowed = narrow(wide);
    if wide < i64::from(i32::MIN) {
        assert_eq!(narrowed, i32::MIN);
    } else if wide > i64::from(i32::MAX) {
        assert_eq!(narrowed, i32::MAX);
    } else {
        assert_eq!(i64::from(narrowed), wide);
    }

    let a: i32 = kani::any();
    let b: i32 = kani::any();
    let exact = div_one_trunc(i64::from(a) * i64::from(b));
    let product = mul(a, b);
    assert_eq!(product, narrow(exact));
    assert_eq!(mul(a, ONE), a);
    assert_eq!(mul(a, 0), 0);

    kani::cover!(wide > i64::from(i32::MAX));
    kani::cover!(wide < i64::from(i32::MIN));
    kani::cover!(exact > i64::from(i32::MAX));
    kani::cover!(exact < i64::from(i32::MIN));
}

#[cfg(kani)]
#[kani::proof]
fn q12_20_lerp_bounds() {
    let a: i32 = kani::any();
    let b: i32 = kani::any();
    let t: i32 = kani::any();

    let distance = i64::from(b) - i64::from(a);
    let exact = i64::from(a) + div_one_trunc(distance * i64::from(t));
    let blended = lerp(a, b, t);
    assert_eq!(blended, narrow(exact));
    assert_eq!(lerp(a, b, 0), a);
    assert_eq!(lerp(a, b, ONE), b);
    assert_eq!(lerp(a, a, t), a);

    kani::cover!(exact > i64::from(i32::MAX));
    kani::cover!(exact < i64::from(i32::MIN));
    kani::cover!(a > b && t > 0 && t < ONE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconstruction_at_boundaries() {
        for rate in [i64::MIN, -SECOND - 1, -1, 0, 1, SECOND + 1, i64::MAX] {
            for ticks in [i64::MIN, -1, 0, 1, SECOND, i64::MAX] {
                for carry in [i32::MIN, -1, 0, 1, i32::MAX] {
                    let mut residual = carry;
                    let total = rate.saturating_mul(ticks).saturating_add(i64::from(carry));
                    let distance = integrate(rate, ticks, &mut residual);
                    assert_eq!(distance * SECOND + i64::from(residual), total);
                    assert!(valid_carry(residual));
                }
            }
        }
    }

    #[test]
    fn rational_crossing_and_remaining_after_extremes() {
        assert_eq!(crossing(0, 10, 5), Some((5, 10)));
        assert_eq!(crossing(10, 0, 5), Some((5, 10)));
        assert_eq!(crossing(5, 5, 5), None);
        assert_eq!(crossing(0, 10, 11), None);
        assert_eq!(interpolate(i32::MIN, i32::MAX, 1, 2), -1);
        assert_eq!(
            remaining_after(i64::MAX, 1, u32::MAX),
            ((i64::MAX as u128 * u128::from(u32::MAX - 1)) / u128::from(u32::MAX)) as i64
        );
        assert_eq!(remaining_after(-5, 1, 2), 0);
        assert_eq!(remaining_after(100, 1, 0), 0);
    }
}
