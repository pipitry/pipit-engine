use super::{DamageRect, SegmentDiff, VisibleStrips};
use std::time::Duration;

/// The host chooses which slots can safely retain their previous output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlotKind<'a> {
    Ui,
    /// Always draw, e.g. an interactive preview without a retained target.
    Live,
    /// Retained background. Use the unclipped projection and these scissors.
    Background(&'a VisibleStrips),
}

/// Optional sizing advice only. No tile implementation or backend is required.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileBackendHint {
    pub tile_size: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentDecision<'a> {
    /// Reuse this layer; still composite it at its place in paint order.
    CacheHitZeroDraw,
    PartialScissor {
        rects: &'a [DamageRect],
        tile_hint: Option<TileBackendHint>,
    },
    /// Draw the entire layer. Retain the result iff cache_active() is true.
    FullGpu,
    PeriodicStep {
        redraw_now: bool,
        visible_strips: &'a [DamageRect],
    },
}

/// One state machine per cache identity. The host supplies monotonic time, not
/// a frame number. Reset this router if a requested redraw was not committed.
#[derive(Default)]
pub struct AdaptiveRouter {
    cached: bool,
    streak: u8,
    last_tick: Option<Duration>,
    phase: u128,
    previous_strips: Vec<DamageRect>,
    /// Passed through only for partial redraws. Absent by default.
    pub tile_hint: Option<TileBackendHint>,
}

impl AdaptiveRouter {
    /// After decide(), indicates whether to keep/update the UI cache. On the
    /// admission frame FullGpu seeds it; never assume a cold cache is valid.
    pub fn cache_active(&self) -> bool {
        self.cached
    }

    pub fn reset(&mut self) {
        self.cached = false;
        self.streak = 0;
        self.last_tick = None;
        self.phase = 0;
        self.previous_strips.clear();
    }

    /// UI diffs concern only UI layers. Live slots always run, and background
    /// slots use their own clock and visibility, never a UI cache hit. Any
    /// interaction wakes a background immediately, without an admission delay.
    pub fn decide<'a>(
        &mut self,
        now: Duration,
        diff: &'a SegmentDiff,
        interactive: bool,
        slot_kind: SlotKind<'a>,
        memory_pressure: bool,
    ) -> SegmentDecision<'a> {
        match slot_kind {
            SlotKind::Live => {
                self.reset();
                SegmentDecision::FullGpu
            }
            SlotKind::Background(visible) => {
                self.cached = false;
                self.streak = 0;
                let redraw_now = self.tick(now, interactive, visible, memory_pressure);
                SegmentDecision::PeriodicStep {
                    redraw_now,
                    visible_strips: &visible.strips,
                }
            }
            SlotKind::Ui => {
                self.last_tick = None;
                self.ui(diff, memory_pressure)
            }
        }
    }

    fn ui<'a>(&mut self, diff: &'a SegmentDiff, pressure: bool) -> SegmentDecision<'a> {
        // Two cheap observations to enter, three expensive observations to
        // leave. One spike still repaints the cache; it must not become stale.
        let was_cached = self.cached;
        let cheap = !pressure && !matches!(diff, SegmentDiff::Full);
        if cheap == self.cached {
            self.streak = 0;
        } else {
            self.streak += 1;
            let threshold = if cheap { 2 } else { 3 };
            if self.streak >= threshold {
                self.cached = cheap;
                self.streak = 0;
            }
        }
        if !was_cached || !self.cached {
            return SegmentDecision::FullGpu;
        }
        match diff {
            SegmentDiff::Unchanged => SegmentDecision::CacheHitZeroDraw,
            SegmentDiff::Partial { rects, .. } => SegmentDecision::PartialScissor {
                rects,
                tile_hint: self.tile_hint,
            },
            SegmentDiff::Full => SegmentDecision::FullGpu,
        }
    }

    /// Use the same policy when stepping the entire host instead of a slot.
    pub fn background_fps(visible: &VisibleStrips, pressure: bool) -> u32 {
        if pressure || visible.occluded_ratio >= 0.5 {
            24
        } else {
            30
        }
    }
    fn tick(
        &mut self,
        now: Duration,
        interactive: bool,
        visible: &VisibleStrips,
        pressure: bool,
    ) -> bool {
        let elapsed = self
            .last_tick
            .replace(now)
            .and_then(|last| now.checked_sub(last));
        // Never expose pixels skipped behind a previously opaque panel.
        let moved = self.previous_strips != visible.strips;
        if moved {
            self.previous_strips.clone_from(&visible.strips);
        }
        if interactive || moved || elapsed.is_none() {
            self.phase = 0;
            return true;
        }
        // Integer phase accumulation avoids 30 Hz slipping to 20 Hz at a
        // quantized 60 Hz clock. Drop missed frames, keep fractional credit.
        let hz = u128::from(Self::background_fps(visible, pressure));
        self.phase += elapsed.map_or(0, |dt| dt.as_nanos()) * hz;
        if self.phase < 1_000_000_000 {
            return false;
        }
        self.phase %= 1_000_000_000;
        true
    }
}
