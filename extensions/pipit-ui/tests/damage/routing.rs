use super::*;
use SegmentDecision::*;
use std::time::Duration;

#[test]
fn admission_seeds_before_hits_and_one_spike_does_not_evict() {
    let mut r = AdaptiveRouter::default();
    let hint = TileBackendHint {
        tile_size: [32, 32],
    };
    r.tile_hint = Some(hint);
    let clean = SegmentDiff::Unchanged;
    let full = SegmentDiff::Full;
    for diff in [&full, &clean, &full, &clean] {
        assert_eq!(
            r.decide(Duration::ZERO, diff, false, SlotKind::Ui, false),
            FullGpu
        );
        assert!(!r.cache_active());
    }
    assert_eq!(
        r.decide(Duration::ZERO, &clean, false, SlotKind::Ui, false),
        FullGpu
    );
    assert!(r.cache_active());
    assert_eq!(
        r.decide(Duration::ZERO, &clean, false, SlotKind::Ui, false),
        CacheHitZeroDraw
    );
    assert_eq!(
        r.decide(Duration::ZERO, &full, false, SlotKind::Ui, false),
        FullGpu
    );
    assert!(r.cache_active());
    let mut t = SegmentDamageTracker::default();
    observe(&mut t, vec![]);
    let diff = observe(&mut t, vec![panel(20.)]);
    assert_eq!(
        r.decide(Duration::ZERO, &diff, true, SlotKind::Ui, false),
        PartialScissor {
            rects: partial(&diff),
            tile_hint: Some(hint)
        }
    );
    for pressure in [true, false, true, true] {
        assert_eq!(
            r.decide(Duration::ZERO, &clean, false, SlotKind::Ui, pressure),
            CacheHitZeroDraw
        );
    }
    assert_eq!(
        r.decide(Duration::ZERO, &clean, false, SlotKind::Ui, true),
        FullGpu
    );
    assert!(!r.cache_active());
    assert_eq!(
        r.decide(Duration::ZERO, &clean, false, SlotKind::Live, false),
        FullGpu
    );
}

#[test]
fn quantized_idle_clock_stays_at_24_to_30_hz_and_interaction_never_waits() {
    let target = [0, 0, 100, 100];
    let plain = compute_visible_strips(target, &[]);
    let covered = subtract_occluder(target, [0, 0, 60, 100]);
    for (visible, pressure, hz) in [
        (&plain, false, 30),
        (&covered, false, 24),
        (&plain, true, 24),
    ] {
        let mut r = AdaptiveRouter::default();
        let mut count = 0;
        for frame in 0..=60 {
            let now = Duration::from_millis(frame * 1000 / 60);
            let decision = r.decide(
                now,
                &SegmentDiff::Unchanged,
                false,
                SlotKind::Background(visible),
                pressure,
            );
            let PeriodicStep {
                redraw_now,
                visible_strips,
            } = decision
            else {
                panic!()
            };
            assert_eq!(visible_strips, visible.strips);
            count += usize::from(redraw_now);
        }
        assert_eq!(count, 1 + hz);
        for (ms, interactive, redraw) in [
            (1001, false, false),
            (1002, true, true),
            (1003, true, true),
            (1010, false, false),
            (500, false, true),
        ] {
            assert_eq!(
                r.decide(
                    Duration::from_millis(ms),
                    &SegmentDiff::Unchanged,
                    interactive,
                    SlotKind::Background(visible),
                    pressure
                ),
                PeriodicStep {
                    redraw_now: redraw,
                    visible_strips: &visible.strips
                }
            );
        }
    }
}

#[test]
fn a_moving_occluder_cannot_expose_an_unpainted_strip() {
    let mut r = AdaptiveRouter::default();
    for x in [0, 20] {
        let visible = subtract_occluder([0, 0, 100, 100], [x, 0, 60, 100]);
        assert_eq!(
            r.decide(
                Duration::ZERO,
                &SegmentDiff::Unchanged,
                false,
                SlotKind::Background(&visible),
                false
            ),
            PeriodicStep {
                redraw_now: true,
                visible_strips: &visible.strips
            }
        );
    }
}
