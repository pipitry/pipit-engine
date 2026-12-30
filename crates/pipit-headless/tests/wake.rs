#![forbid(unsafe_code)]

use pipit_headless::{
    DrawFeedback::{self, *},
    EngineRunner, Frame,
    WakeEvent::{self, *},
    WakePolicy::{self, *},
    clock,
    ecs::Schedule,
};
use std::time::Duration;

const SECOND: u64 = clock::SECOND;
const GAP: u64 = SECOND / clock::HZ as u64;
const INPUT: WakeEvent = Input { focused: true };
const BLURRED: WakeEvent = Input { focused: false };
const MODES: [WakePolicy; 4] = [Continuous, Reactive, StaticSleep, OccludedThrottle];

struct Host(EngineRunner<u8, (), ()>);

impl Default for Host {
    fn default() -> Self {
        Self(EngineRunner::new(
            Duration::ZERO,
            (),
            Schedule::new([0]).unwrap(),
        ))
    }
}

impl Host {
    fn poll(&mut self, ns: u64, mode: WakePolicy, event: WakeEvent, result: DrawFeedback) -> Frame {
        let mut called = false;
        let frame = self
            .0
            .advance(Duration::from_nanos(ns), mode, event, |()| {
                called = true;
                result
            })
            .unwrap();
        assert_eq!(called, frame.draw_requested());
        assert_eq!(frame.feedback(), called.then_some(result));
        frame
    }
}

#[test]
fn static_does_not_spin_and_dirty_bursts_coalesce_without_postponement() {
    let mut host = Host::default();
    let mut poll = |ns, event| host.poll(ns, StaticSleep, event, Presented);
    let cold = poll(0, Idle);
    assert_eq!((cold.feedback(), cold.next_wake()), (None, None));
    assert_eq!(poll(0, Dirty).feedback(), Some(Presented));
    for t in [0, 1, GAP / 2, GAP - 1] {
        let frame = poll(t, Dirty);
        assert!(!frame.draw_requested());
        assert_eq!(frame.next_wake(), Some(Duration::from_nanos(GAP)));
    }
    let ready = poll(GAP, Idle);
    assert_eq!(
        (ready.feedback(), ready.next_wake()),
        (Some(Presented), None)
    );
    for t in 1..=1000 {
        let frame = poll(t * SECOND, Idle);
        assert_eq!(
            (frame.ticks(), frame.feedback(), frame.next_wake()),
            (0, None, None)
        );
    }
}

#[test]
fn focused_input_can_wake_early_but_blurred_input_never_bypasses_pacing() {
    for policy in MODES {
        let mut host = Host::default();
        assert!(host.poll(0, policy, Dirty, Presented).draw_requested());
        for event in [BLURRED, Dirty, Idle] {
            assert!(!host.poll(1, policy, event, Presented).draw_requested());
        }
        assert!(host.poll(1, policy, INPUT, Presented).draw_requested());
        assert!(!host.poll(2, policy, BLURRED, Presented).draw_requested());
    }
}

#[test]
fn ordinary_events_cannot_shorten_or_restart_failure_backoff_across_modes() {
    for failure in [NotSubmitted, SubmittedInvisible] {
        let mut host = Host::default();
        let first = host.poll(3, Reactive, INPUT, failure);
        assert_eq!(first.feedback(), Some(failure));
        let retry = SECOND + 3;
        for mode in MODES {
            for event in [Idle, Dirty, INPUT, BLURRED] {
                let frame = host.poll(retry - 1, mode, event, Presented);
                assert_eq!(frame.feedback(), None);
                assert_eq!(frame.next_wake(), Some(Duration::from_nanos(retry)));
            }
        }
        let again = host.poll(retry, StaticSleep, Idle, failure);
        assert_eq!(
            again.next_wake(),
            Some(Duration::from_nanos(retry + SECOND))
        );
        let restored = host.poll(retry + 1, StaticSleep, SurfaceRestored, Presented);
        assert_eq!(restored.feedback(), Some(Presented));
        assert_eq!(restored.next_wake(), None);
    }
}

#[test]
fn occluded_probe_observes_the_full_interval_even_under_constant_dirt() {
    let mut host = Host::default();
    for second in 0..3 {
        let start = second * SECOND;
        let probe = host.poll(start, OccludedThrottle, Idle, Presented);
        assert!(probe.draw_requested());
        let deadline = Some(Duration::from_secs(second + 1));
        assert_eq!(probe.next_wake(), deadline);
        for offset in [0, GAP, SECOND / 2, SECOND - 1] {
            let early = host.poll(start + offset, OccludedThrottle, Dirty, Presented);
            assert_eq!(
                (early.ticks(), early.feedback(), early.next_wake()),
                (0, None, deadline)
            );
        }
    }
}

#[test]
fn failed_surface_cannot_spin_at_the_end_of_time() {
    let mut runner = EngineRunner::<_, _, ()>::new(Duration::MAX, (), Schedule::new([0]).unwrap());
    let attempt = runner
        .advance(Duration::MAX, Continuous, Idle, |_| SubmittedInvisible)
        .unwrap();
    assert_eq!(attempt.next_wake(), None);
    let blocked = runner
        .advance(Duration::MAX, Continuous, INPUT, |_| unreachable!())
        .unwrap();
    assert_eq!(
        (blocked.ticks(), blocked.feedback(), blocked.next_wake()),
        (0, None, None)
    );
}
