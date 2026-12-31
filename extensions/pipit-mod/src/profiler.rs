//! Optional host telemetry. Never used to schedule callbacks or control simulation.
use super::{BTreeMap, MAX_TOPIC_BYTES, ModError, Result};
use std::time::Instant;

pub const MAX_PROFILER_WINDOW: usize = 2048;
pub const MAX_PROFILER_SERIES: usize = 1024;
pub const MAX_FRAME_BUDGET_NS: u64 = 60_000_000_000;

#[derive(Clone, Copy, Debug)]
pub struct ProfilerConfig {
    pub window_size: usize,
    pub frame_budget_ns: Option<u64>,
    pub max_series: usize,
}
impl Default for ProfilerConfig {
    fn default() -> Self {
        Self {
            window_size: 256,
            frame_budget_ns: None,
            max_series: 256,
        }
    }
}

/// Percentiles and samples cover the last window. All other fields are
/// saturating lifetime counters (or lifetime high-water mark) since reset.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct LatencyStats {
    pub samples: usize,
    pub p50_ns: u64,
    pub p95_ns: u64,
    pub p99_ns: u64,
    pub max_ns: u64,
    pub total_ns: u64,
    pub calls: u64,
    pub faults: u64,
    pub batch_items: u64,
    pub over_budget: u64,
}

#[derive(Default)]
struct Series {
    totals: LatencyStats,
    window: Vec<u64>,
    next: usize,
}
impl Series {
    fn add(&mut self, config: ProfilerConfig, ns: u64, fault: bool, items: usize) {
        let counters = &mut self.totals;
        counters.calls = counters.calls.saturating_add(1);
        counters.total_ns = counters.total_ns.saturating_add(ns);
        counters.max_ns = counters.max_ns.max(ns);
        counters.faults = counters.faults.saturating_add(u64::from(fault));
        counters.batch_items = counters.batch_items.saturating_add(items as u64);
        if config.frame_budget_ns.is_some_and(|budget| ns > budget) {
            counters.over_budget = counters.over_budget.saturating_add(1);
        }
        if self.window.len() < config.window_size {
            self.window.push(ns);
        } else {
            self.window[self.next] = ns;
            self.next = (self.next + 1) % config.window_size;
        }
    }
    fn summary(&self) -> LatencyStats {
        let mut window = self.window.clone();
        window.sort_unstable();
        let samples = window.len();
        let rank = |p: usize| {
            if samples == 0 {
                0
            } else {
                window[(samples * p).div_ceil(100) - 1]
            }
        };
        LatencyStats {
            samples,
            p50_ns: rank(50),
            p95_ns: rank(95),
            p99_ns: rank(99),
            ..self.totals
        }
    }
}

#[derive(Default)]
struct Owner {
    all: Series,
    topics: BTreeMap<String, Series>,
}

#[derive(Default)]
pub struct ModProfiler {
    config: ProfilerConfig,
    owners: BTreeMap<String, Owner>,
    series: usize,
    ticks: Series,
    dropped: u64,
}
impl ModProfiler {
    pub fn new(config: ProfilerConfig) -> Result<Self> {
        if !(1..=MAX_PROFILER_WINDOW).contains(&config.window_size)
            || !(1..=MAX_PROFILER_SERIES).contains(&config.max_series)
            || config
                .frame_budget_ns
                .is_some_and(|ns| ns > MAX_FRAME_BUDGET_NS)
        {
            return Err(ModError::Quota);
        }
        Ok(Self {
            config,
            ..Self::default()
        })
    }

    /// False for overlong labels or a new series beyond the cap. Dropped
    /// observations never evict existing owners or change dispatch outcomes.
    pub fn record_call(
        &mut self,
        owner: &str,
        topic: &str,
        elapsed_ns: u64,
        faulted: bool,
        batch_items: usize,
    ) -> bool {
        if owner.len() > MAX_TOPIC_BYTES
            || topic.len() > MAX_TOPIC_BYTES
            || (self.series == self.config.max_series
                && !self
                    .owners
                    .get(owner)
                    .is_some_and(|o| o.topics.contains_key(topic)))
        {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        }
        let entry = match self.owners.get_mut(owner) {
            Some(o) => o,
            None => self.owners.entry(owner.into()).or_default(),
        };
        let series = match entry.topics.get_mut(topic) {
            Some(s) => s,
            None => {
                self.series += 1;
                entry.topics.entry(topic.into()).or_default()
            }
        };
        series.add(self.config, elapsed_ns, faulted, batch_items);
        entry.all.add(self.config, elapsed_ns, faulted, batch_items);
        true
    }
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
    pub fn record_tick(&mut self, elapsed_ns: u64) {
        self.ticks.add(self.config, elapsed_ns, false, 0);
    }
    pub fn tick_summary(&self) -> LatencyStats {
        self.ticks.summary()
    }
    pub fn owner_summary(&self, owner: &str) -> Option<LatencyStats> {
        Some(self.owners.get(owner)?.all.summary())
    }
    pub fn series_summary(&self, owner: &str, topic: &str) -> Option<LatencyStats> {
        Some(self.owners.get(owner)?.topics.get(topic)?.summary())
    }
    /// Lifetime total time descending; owner and topic break ties lexically.
    pub fn top_offenders(&self, limit: usize) -> Vec<(&str, &str, LatencyStats)> {
        let mut entries: Vec<_> = self
            .owners
            .iter()
            .flat_map(|(owner, o)| {
                o.topics
                    .iter()
                    .map(move |(topic, s)| (owner.as_str(), topic.as_str(), s))
            })
            .collect();
        entries.sort_by_key(|(_, _, s)| std::cmp::Reverse(s.totals.total_ns));
        entries
            .into_iter()
            .take(limit)
            .map(|(o, t, s)| (o, t, s.summary()))
            .collect()
    }
    pub fn reset(&mut self) {
        *self = Self {
            config: self.config,
            ..Self::default()
        };
    }

    pub(crate) fn measure(
        &mut self,
        owner: &str,
        topic: &str,
        items: usize,
        call: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        // Record on unwind too; FaultIsolator remains the sole panic boundary.
        struct Sample<'a> {
            profiler: &'a mut ModProfiler,
            owner: &'a str,
            topic: &'a str,
            start: Instant,
            items: usize,
            failed: bool,
        }
        impl Drop for Sample<'_> {
            fn drop(&mut self) {
                let ns = self.start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
                self.profiler
                    .record_call(self.owner, self.topic, ns, self.failed, self.items);
            }
        }
        let mut sample = Sample {
            profiler: self,
            owner,
            topic,
            start: Instant::now(),
            items,
            failed: true,
        };
        let result = call();
        sample.failed = result.is_err();
        result
    }
}
