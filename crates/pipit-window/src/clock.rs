//! Host deltas only: no simulation accumulator or catch-up steps.
#![forbid(unsafe_code)]
use std::time::Duration;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FrameCount(pub u64);

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockMode {
    #[default]
    Real,
    /// Apply pause and speed, then cap the resulting virtual delta.
    Virtual,
    /// One deterministic virtual step for each nonzero host tick.
    Manual(Duration),
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameDelta {
    pub real: Duration,
    pub virtual_delta: Duration,
    pub frame: FrameCount,
}

#[derive(Clone, Debug)]
pub struct HostClock {
    pub mode: ClockMode,
    pub paused: bool,
    pub max_delta: Duration,
    speed: f64,
    frame: FrameCount,
    last: Option<Duration>,
}

impl Default for HostClock {
    fn default() -> Self {
        Self::new(ClockMode::Real)
    }
}

impl HostClock {
    pub fn new(mode: ClockMode) -> Self {
        Self {
            mode,
            paused: false,
            max_delta: Duration::from_millis(250),
            speed: 1.,
            frame: FrameCount(0),
            last: None,
        }
    }

    pub fn frame(&self) -> FrameCount {
        self.frame
    }

    pub fn set_speed(&mut self, speed: f64) -> Result<(), &'static str> {
        if !speed.is_finite() || speed < 0. {
            return Err("expected finite nonnegative speed");
        }
        self.speed = speed;
        Ok(())
    }

    /// Alternative to `advance` for hosts with absolute timestamps. The first
    /// sample sets the origin; duplicates and regressions never move it back.
    pub fn advance_to(&mut self, now: Duration) -> FrameDelta {
        let last = self.last.get_or_insert(now);
        let delta = now.saturating_sub(*last);
        *last = now.max(*last);
        self.advance(delta)
    }

    pub fn advance(&mut self, raw_delta: Duration) -> FrameDelta {
        if raw_delta.is_zero() {
            return FrameDelta {
                frame: self.frame,
                ..FrameDelta::default()
            };
        }
        let virtual_delta = match self.mode {
            ClockMode::Real => raw_delta,
            ClockMode::Manual(step) => step,
            ClockMode::Virtual if self.paused => Duration::ZERO,
            ClockMode::Virtual if self.speed == 1. => raw_delta.min(self.max_delta),
            ClockMode::Virtual => Duration::try_from_secs_f64(raw_delta.as_secs_f64() * self.speed)
                .unwrap_or(Duration::MAX)
                .min(self.max_delta),
        };
        self.frame.0 = self.frame.0.saturating_add(1);
        FrameDelta {
            real: raw_delta,
            virtual_delta,
            frame: self.frame,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rollback_does_not_count_or_inflate_the_next_tick() {
        let mut clock = HostClock::default();
        for t in [8, 8, 7, 0] {
            assert_eq!(
                clock.advance_to(Duration::from_secs(t)),
                FrameDelta::default()
            );
        }
        let tick = clock.advance_to(Duration::from_secs(10));
        assert_eq!(tick.real, Duration::from_secs(2));
        assert_eq!(tick.virtual_delta, tick.real);
        assert_eq!(tick.frame, FrameCount(1));
    }

    #[test]
    fn virtual_controls_leave_raw_time_and_manual_steps_alone() {
        let mut clock = HostClock::new(ClockMode::Virtual);
        let dt = Duration::from_millis(50);
        clock.set_speed(2.).unwrap();
        for invalid in [-1., f64::NAN, f64::INFINITY] {
            assert!(clock.set_speed(invalid).is_err());
        }
        assert_eq!(clock.advance(dt).virtual_delta, dt * 2);
        assert_eq!(clock.advance(Duration::MAX).virtual_delta, clock.max_delta);
        clock.paused = true;
        let paused = clock.advance(dt);
        assert!(paused.virtual_delta.is_zero());
        assert_eq!(paused.real, dt);
        clock.mode = ClockMode::Manual(dt);
        assert_eq!(clock.advance(Duration::ZERO).frame, paused.frame);
        assert_eq!(clock.advance(dt * 50).virtual_delta, dt);
        assert_eq!(clock.frame(), FrameCount(4));
    }
}
