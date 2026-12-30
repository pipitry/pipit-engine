use crate::Step;

/// An independent elapsed or remaining duration, advanced explicitly by the host.
/// Serializes exactly like [`Step`], including in legacy motion snapshots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct FixedTimer(Step);

impl FixedTimer {
    pub const fn new(duration: Step) -> Self {
        Self(duration)
    }

    pub const fn duration(self) -> Step {
        self.0
    }

    /// Reject negative substeps in deserialized data before resuming simulation.
    pub const fn is_valid(self) -> bool {
        self.0.is_valid()
    }

    /// Import an external edit without requantizing our own rounded projection.
    pub fn sync(&mut self, seconds: f32) -> Step {
        if self.0.as_secs() != seconds {
            self.0 = Step::seconds(seconds);
        }
        self.0
    }

    /// Count down, saturating at zero.
    pub fn spend(&mut self, step: Step) -> Step {
        self.0 = self.0.remaining(step);
        self.0
    }

    /// Count up, saturating at the largest representable duration.
    pub fn advance(&mut self, step: Step) -> Step {
        self.0 = self.0.plus(step);
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FixedMotion;

    #[test]
    fn projected_seconds_preserve_substeps_until_an_external_edit() {
        let mut timer = FixedTimer::new(Step::SECOND);
        let exact = timer.advance(Step::from_substeps(1));
        assert_eq!(timer.sync(1.0), exact);
        assert_eq!(timer.spend(Step::SECOND).substeps(), 1);
        assert_eq!(timer.spend(Step::TICK), Step::ZERO);
        assert_eq!(timer.sync(2.0), Step::SECOND.plus(Step::SECOND));
        let max = Step::from_substeps(i64::MAX);
        assert_eq!(FixedTimer::new(max).advance(Step::TICK), max);
        assert!(!serde_json::from_str::<FixedTimer>("-1").unwrap().is_valid());
    }

    #[test]
    fn legacy_timers_keep_scalar_wire_values_and_independent_rounding() {
        let snapshot = r#"{"position":[0,0],"carry":[0,0],"gravity":0,"vertical_rate":0,"lifetime":60000001,"age":60000001}"#;
        let mut motion: FixedMotion = serde_json::from_str(snapshot).unwrap();
        assert_eq!(serde_json::to_string(&motion).unwrap(), snapshot);
        assert_eq!(motion.lifetime(1.0).substeps(), 60_000_001);
        let mut remaining = 1.0;
        motion.spend(&mut remaining, Step::SECOND);
        let mut age = 1.0;
        motion.advance_age(&mut age, Step::TICK);
        assert_eq!(motion.age(age).substeps(), 61_000_001);
        assert_eq!(motion.lifetime(remaining).substeps(), 1);
    }
}
