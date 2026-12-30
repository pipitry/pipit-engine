//! Fixed-timestep clock accumulator and substep time quantization.

/// Fixed simulation tick frequency (60 Hz).
pub const HZ: u32 = 60;
/// Exact integer substeps per simulation tick (1/60 s = 1,000,000 substeps).
pub const SUBSTEPS: u32 = 1_000_000;
/// Substeps per simulated second (`HZ * SUBSTEPS`).
pub const SUBSTEPS_PER_SECOND: u32 = HZ * SUBSTEPS;
/// Nanoseconds per second.
pub const SECOND: u64 = 1_000_000_000;
/// Maximum catch-up simulation steps produced from a single host frame.
pub const MAX_STEPS: u64 = 48;
/// Initial credit bias (half a tick-scaled nanosecond) matching `Duration` rounding of `1/60 s`.
pub const INITIAL_CREDIT: u64 = HZ as u64 / 2;

/// Accumulate host frame nanoseconds into tick-scaled credit and return bounded catch-up steps.
#[inline]
pub fn accumulate(credit: &mut u64, ns: u64) -> u64 {
    *credit = credit.saturating_add(ns.saturating_mul(u64::from(HZ)));
    (*credit / SECOND).min(MAX_STEPS)
}

/// Consume one simulation step from accumulated credit.
#[inline]
pub fn consume(credit: u64) -> Option<u64> {
    credit.checked_sub(SECOND)
}

/// Exact cumulative elapsed duration for `step` ticks at [`HZ`] Hz.
/// Every 3 steps is exactly 50 ms; every 60 steps is exactly 1 s.
#[inline]
pub const fn elapsed(step: u64) -> core::time::Duration {
    core::time::Duration::new(
        step / HZ as u64,
        ((step % HZ as u64 * SECOND + (HZ / 2) as u64) / HZ as u64) as u32,
    )
}

/// Quantize a floating-point duration in seconds into integer substeps.
/// Snaps `f32` values that round-trip to an exact integer number of ticks.
#[inline]
pub fn substeps(seconds: f32) -> u64 {
    if seconds == 1.0 / HZ as f32 || seconds == 0.016_666_666_f32 {
        return u64::from(SUBSTEPS);
    }
    let t = (f64::from(seconds) * f64::from(SUBSTEPS_PER_SECOND)).round() as u64;
    canonical_time(t, seconds)
}

#[inline]
fn canonical_time(value: u64, seconds: f32) -> u64 {
    let unit = u64::from(SUBSTEPS);
    let steps = value.saturating_add(unit / 2) / unit;
    if (steps as f64 / f64::from(HZ)) as f32 == seconds {
        steps.saturating_mul(unit)
    } else {
        value
    }
}

/// Number of whole fixed steps needed to cover `seconds`.
#[inline]
pub fn ticks_for(seconds: f32) -> u32 {
    substeps(seconds)
        .div_ceil(u64::from(SUBSTEPS))
        .min(u64::from(u32::MAX)) as u32
}

#[cfg(kani)]
#[kani::proof]
fn frame_credit() {
    let mut credit: u64 = kani::any();
    let n = accumulate(&mut credit, kani::any());
    assert!(n <= MAX_STEPS);
    assert!(n * SECOND <= credit);
    let i: u64 = kani::any();
    if i < n {
        let left = credit - i * SECOND;
        assert_eq!(consume(left), Some(credit - (i + 1) * SECOND));
    }
    kani::cover!(n == 0);
    kani::cover!(n == MAX_STEPS && credit == u64::MAX);
}

#[cfg(kani)]
#[kani::proof]
#[kani::solver(z3)]
fn elapsed_subsec_bounds_and_exact_seconds() {
    let step: u64 = kani::any();
    let d = elapsed(step);
    assert_eq!(d.as_secs(), step / u64::from(HZ));
    assert!(d.subsec_nanos() < SECOND as u32);
    if step % u64::from(HZ) == 0 {
        assert_eq!(d.subsec_nanos(), 0);
    }
    if step % u64::from(HZ) == 3 {
        assert_eq!(d.subsec_nanos(), 50_000_000);
    }
    kani::cover!(step == 0);
    kani::cover!(step == u64::MAX);
    kani::cover!(step % u64::from(HZ) == 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_aligns_on_50ms_and_seconds() {
        assert_eq!(elapsed(0), core::time::Duration::ZERO);
        assert_eq!(elapsed(3), core::time::Duration::from_millis(50));
        assert_eq!(elapsed(60), core::time::Duration::from_secs(1));
        assert_eq!(elapsed(3600), core::time::Duration::from_secs(60));
    }

    #[test]
    fn substeps_snaps_exact_ticks_and_rejects_negative() {
        assert_eq!(substeps(1.0 / 60.0), u64::from(SUBSTEPS));
        assert_eq!(substeps(0.016_666_666_f32), u64::from(SUBSTEPS));
        assert_eq!(substeps(1.0), u64::from(SUBSTEPS_PER_SECOND));
        assert_eq!(substeps(-1.0), 0);
        assert_eq!(substeps(f32::NAN), 0);
        assert_eq!(ticks_for(0.1), 6);
        assert_eq!(ticks_for(0.100_001), 7);
    }
}
