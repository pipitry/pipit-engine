//! Exhaustive short histories on a 50 ms grid. The oracle counts three
//! ticks per quantum and uses absolute request times, not clock credit.
#![forbid(unsafe_code)]

use pipit_headless::{
    DrawFeedback::{self, *},
    EngineRunner,
    WakeEvent::{self, *},
    WakePolicy::{self, *},
    ecs::Schedule,
};
use std::time::Duration;

type Action = (u64, WakePolicy, WakeEvent, DrawFeedback);
const ACTIONS: &[Action] = &[
    (0, StaticSleep, Idle, Presented),
    (0, StaticSleep, Dirty, Presented),
    (1, StaticSleep, Input { focused: false }, NotSubmitted),
    (1, Continuous, Idle, Presented),
    (0, Continuous, Input { focused: true }, SubmittedInvisible),
    (19, Continuous, Dirty, NotSubmitted),
    (0, Reactive, SurfaceRestored, Presented),
    (1, Reactive, SurfaceRestored, NotSubmitted),
    (20, Reactive, Idle, Presented),
    (0, OccludedThrottle, Dirty, SubmittedInvisible),
    (1, OccludedThrottle, Input { focused: true }, Presented),
    (19, OccludedThrottle, Idle, Presented),
    (20, OccludedThrottle, Dirty, Presented),
];

#[derive(Default)]
struct Oracle {
    time: u64,
    paused: bool,
    passes: u64,
    dirty: bool,
    last_request: Option<u64>,
    failed: bool,
}

impl Oracle {
    fn step(&mut self, (delta, mode, event, answer): Action) -> (u64, bool, Option<Duration>) {
        self.time += delta;
        let hidden = mode == OccludedThrottle;
        let pause = hidden || mode == StaticSleep;
        let ticks = if pause || self.paused {
            0
        } else {
            (delta * 3).min(48)
        };
        self.paused = pause;
        self.passes += ticks;

        let cold = self.last_request.is_none();
        self.dirty |= event == Dirty || (mode == Continuous && (cold || ticks > 0));
        let age = self.time - self.last_request.unwrap_or(0);
        let request = if event == SurfaceRestored {
            true
        } else if self.failed {
            age >= 20
        } else if matches!(event, Input { focused: true }) {
            true
        } else if hidden {
            cold || age >= 20
        } else {
            self.dirty && (cold || age > 0)
        };
        if request {
            self.last_request = Some(self.time);
            self.failed = answer != Presented;
            self.dirty = self.failed;
        }

        let mut deadline = u64::MAX;
        if !pause {
            deadline = self.time * 50_000_000 + 16_666_667;
        }
        if self.failed || hidden || self.dirty {
            let gap = if self.failed || hidden {
                1_000_000_000
            } else {
                16_666_666
            };
            deadline = deadline.min(self.last_request.unwrap() * 50_000_000 + gap);
        }
        (
            ticks,
            request,
            (deadline != u64::MAX).then(|| Duration::from_nanos(deadline)),
        )
    }
}

#[test]
fn five_poll_histories_match_quantized_oracle() {
    let histories = ACTIONS.len().pow(5);
    for id in 0..histories {
        let mut plan = Schedule::<_, u64, ()>::new(["tick"]).unwrap();
        plan.add_system("tick", "pass", |count| {
            *count += 1;
            Ok(())
        })
        .unwrap();
        let mut engine = EngineRunner::new(Duration::ZERO, 0, plan);
        let mut model = Oracle::default();
        let mut code = id;
        for step in 0..5 {
            let action @ (_, mode, event, answer) = ACTIONS[code % ACTIONS.len()];
            code /= ACTIONS.len();
            let expected = model.step(action);
            let now = Duration::from_millis(model.time * 50);
            let frame = engine.advance(now, mode, event, |_| answer).unwrap();
            let actual = (frame.ticks(), frame.draw_requested(), frame.next_wake());
            assert_eq!(actual, expected, "history {id} step {step}: {action:?}");
            assert_eq!(*engine.world(), model.passes);
            assert_eq!(frame.feedback(), expected.1.then_some(answer));
            assert!(frame.next_wake().is_none_or(|at| at > now));
        }
    }
    println!("histories={histories} transitions={}", histories * 5);
}
