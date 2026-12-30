#![forbid(unsafe_code)]

use pipit_headless::{
    DrawFeedback::*,
    EngineRunner, RunError,
    WakeEvent::*,
    WakePolicy::*,
    clock,
    ecs::{Schedule, SystemError},
};
use std::time::Duration as Time;

type Counter = EngineRunner<u8, u64, ()>;

fn counter(epoch: Time) -> Counter {
    let mut schedule = Schedule::new([1]).unwrap();
    schedule
        .add_system(1, "increment", |count| {
            *count += 1;
            Ok(())
        })
        .unwrap();
    EngineRunner::new(epoch, 0, schedule)
}

#[test]
fn exact_deadlines_without_early_ticks_or_spurious_draws() {
    let epoch = Time::from_secs(7);
    let mut runner = counter(epoch);
    let mut requests = 0;
    for tick in 1..=3600 {
        let deadline = epoch + clock::elapsed(tick);
        let early = runner
            .advance(
                deadline - Time::from_nanos(1),
                Reactive,
                Idle,
                |_| unreachable!(),
            )
            .unwrap();
        assert_eq!((early.ticks(), early.next_wake()), (0, Some(deadline)));
        let frame = runner
            .advance(deadline, Continuous, Idle, |world| {
                assert_eq!(*world, tick);
                requests += 1;
                Presented
            })
            .unwrap();
        assert_eq!(frame.ticks(), 1);
        assert_eq!(frame.next_wake(), Some(epoch + clock::elapsed(tick + 1)));
    }
    assert_eq!(requests, 3600);
}

fn replay(polls_per_second: u64) -> Vec<u32> {
    let mut schedule = Schedule::<_, Vec<u32>, ()>::new([0]).unwrap();
    schedule
        .add_system(0, "sequence", |samples| {
            let x = samples.last().copied().unwrap_or(17);
            samples.push(x.wrapping_mul(37).wrapping_add(1));
            Ok(())
        })
        .unwrap();
    let mut runner = EngineRunner::new(Time::ZERO, Vec::new(), schedule);
    for poll in 1..=polls_per_second * 10 {
        let now = Time::from_nanos(poll * clock::SECOND / polls_per_second);
        runner
            .advance(now, Continuous, Idle, |_| SubmittedInvisible)
            .unwrap();
    }
    runner.world().clone()
}

#[test]
fn identical_system_trace_at_different_poll_rates_even_without_visibility() {
    let trace = replay(60);
    assert_eq!(trace.len(), 600);
    for rate in [2, 7, 144, 1000] {
        assert_eq!(trace, replay(rate));
    }
}

#[test]
fn long_stalls_drop_excess_time_but_keep_fractional_credit() {
    let mut runner = counter(Time::ZERO);
    let mut poll = |now| {
        runner
            .advance(now, Reactive, Idle, |_| unreachable!())
            .unwrap()
    };
    let start = Time::from_millis(10);
    assert_eq!(poll(start).ticks(), 0);
    let end = Time::from_secs(3600);
    let batch = poll(end);
    assert_eq!(batch.ticks(), clock::MAX_STEPS);
    let next = end + clock::elapsed(1) - start;
    assert_eq!(poll(end).next_wake(), Some(next));
    assert_eq!(poll(next).ticks(), 1);
    let last = poll(Time::MAX);
    assert_eq!((last.ticks(), last.next_wake()), (clock::MAX_STEPS, None));
    assert_eq!(poll(Time::MAX).ticks(), 0);
    assert_eq!(*runner.world(), 2 * clock::MAX_STEPS + 1);
}

#[test]
fn rollback_rejects_even_a_recovery_event_without_rebasing_either_clock() {
    let previous = Time::from_millis(10);
    let supplied = Time::from_millis(9);
    let mut runner = counter(Time::ZERO);
    runner
        .advance(previous, Continuous, Idle, |_| NotSubmitted)
        .unwrap();
    let result = runner.advance(supplied, StaticSleep, SurfaceRestored, |_| unreachable!());
    assert_eq!(result, Err(RunError::TimeReversed { previous, supplied }));
    let frame = runner
        .advance(clock::elapsed(1), Continuous, Dirty, |_| unreachable!())
        .unwrap();
    assert_eq!((frame.ticks(), *runner.world()), (1, 1));
    assert_eq!(frame.feedback(), None);
}

#[test]
fn sleep_preserves_only_the_pre_sleep_fraction() {
    let mut runner = counter(Time::ZERO);
    for (ms, mode) in [
        (10, Reactive),
        (20, StaticSleep),
        (9990, OccludedThrottle),
        (10000, Continuous),
    ] {
        let frame = runner
            .advance(Time::from_millis(ms), mode, Idle, |_| Presented)
            .unwrap();
        assert_eq!(frame.ticks(), 0);
    }
    let first = Time::from_millis(9990) + clock::elapsed(1);
    let frame = runner
        .advance(first, Reactive, Idle, |_| unreachable!())
        .unwrap();
    assert_eq!(frame.ticks(), 1);
}

#[test]
fn failed_pass_halts_before_drawing_and_requires_explicit_repair() {
    #[derive(Default)]
    struct Ledger {
        started: u32,
        finished: u32,
    }
    let mut schedule = Schedule::<_, Ledger, _>::new(["begin", "end"]).unwrap();
    schedule
        .add_system("begin", "debit", |ledger| {
            ledger.started += 1;
            if ledger.started == 3 {
                Err("incomplete")
            } else {
                Ok(())
            }
        })
        .unwrap();
    schedule
        .add_system("end", "credit", |ledger| {
            ledger.finished += 1;
            Ok(())
        })
        .unwrap();
    let mut runner = EngineRunner::new(Time::ZERO, Ledger::default(), schedule);
    runner
        .advance(Time::ZERO, Continuous, Idle, |_| NotSubmitted)
        .unwrap();
    let failed = runner.advance(
        Time::from_millis(120),
        Continuous,
        SurfaceRestored,
        |_| unreachable!(),
    );
    assert_eq!(
        failed,
        Err(RunError::System {
            completed: 2,
            error: SystemError {
                phase: "begin",
                system: "debit",
                source: "incomplete"
            },
        })
    );
    let restart = Time::from_millis(600);
    let blocked = runner.advance(restart, StaticSleep, Dirty, |_| unreachable!());
    assert_eq!(blocked, Err(RunError::Halted));
    assert_eq!((runner.world().started, runner.world().finished), (3, 2));
    runner.world_mut().finished = 3;
    assert!(runner.recover());
    assert!(!runner.recover());
    let rebase = runner
        .advance(restart, Continuous, Dirty, |_| unreachable!())
        .unwrap();
    assert_eq!(
        (rebase.ticks(), rebase.next_wake()),
        (0, Some(restart + clock::elapsed(1)))
    );
    let resumed = runner
        .advance(
            rebase.next_wake().unwrap(),
            Continuous,
            Idle,
            |_| unreachable!(),
        )
        .unwrap();
    assert_eq!(resumed.ticks(), 1);
    assert_eq!((runner.world().started, runner.world().finished), (4, 4));
}
