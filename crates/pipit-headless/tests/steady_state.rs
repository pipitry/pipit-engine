#![forbid(unsafe_code)]

use allocation_counter::measure;
use pipit_headless::{
    DrawFeedback::*,
    EngineRunner,
    WakeEvent::*,
    WakePolicy::*,
    clock,
    ecs::{Schedule, Table},
};
use std::{hint::black_box, time::Duration};

const ROWS: usize = 128;
const WARMUP: u64 = 120;
const PASSES: u64 = 4096;

#[test]
fn warmed_runner_and_host_decisions_do_not_allocate() {
    let control = measure(|| {
        let mut positive = Vec::with_capacity(black_box(1));
        positive.push(black_box(7u64));
        positive.push(black_box(9));
        black_box(positive);
    });
    assert!(control.count_total >= 2);

    let mut rows = Table::<(u64,)>::with_capacity(ROWS);
    for i in 0..ROWS {
        rows.spawn((i as u64,));
    }
    let mut schedule = Schedule::<_, Table<(u64,)>, ()>::new([0]).unwrap();
    schedule
        .add_system(0, "increment", |rows| {
            let (_, (values,)) = rows.view_mut();
            for value in values {
                *value += 1;
            }
            Ok(())
        })
        .unwrap();
    let mut engine = EngineRunner::new(Duration::ZERO, rows, schedule);
    let mut run = |tick| {
        let now = black_box(clock::elapsed(tick));
        let event = if tick % 120 == 1 {
            SurfaceRestored
        } else {
            Dirty
        };
        let frame = engine
            .advance(now, Continuous, event, |table| {
                black_box(table.view());
                match tick % 120 {
                    0 => SubmittedInvisible,
                    30 => NotSubmitted,
                    _ => Presented,
                }
            })
            .unwrap();
        assert_eq!(frame.ticks(), 1);
        black_box(frame.feedback())
    };
    for tick in 1..=WARMUP {
        let _ = run(tick);
    }
    let (mut skipped, mut invisible, mut rejected, mut visible) = (0, 0, 0, 0);
    let steady = measure(|| {
        for tick in WARMUP + 1..=WARMUP + PASSES {
            match run(tick) {
                None => skipped += 1,
                Some(SubmittedInvisible) => invisible += 1,
                Some(NotSubmitted) => rejected += 1,
                Some(Presented) => visible += 1,
            }
        }
    });
    let (_, (values,)) = engine.world().view();
    assert!(
        values
            .iter()
            .enumerate()
            .all(|(i, x)| *x == i as u64 + WARMUP + PASSES)
    );
    assert!(skipped > 0 && invisible > 0 && rejected > 0 && visible > 0);
    println!(
        "rows={ROWS} warmup={WARMUP} ticks={PASSES} skipped={skipped} invisible={invisible} \
         rejected={rejected} visible={visible} control={} steady={} bytes={}",
        control.count_total, steady.count_total, steady.bytes_total
    );
    assert_eq!((steady.count_total, steady.bytes_total), (0, 0));
}
