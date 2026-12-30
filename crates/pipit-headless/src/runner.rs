use crate::{DrawFeedback, WakeEvent, WakePolicy, clock, wake::Surface};
use pipit_ecs::{Schedule, SystemError};
use std::{error::Error, fmt, time::Duration};

/// Outcome of one accepted host poll, not a submission receipt from the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    ticks: u64,
    feedback: Option<DrawFeedback>,
    next_wake: Option<Duration>,
}

impl Frame {
    /// Number of complete passes through the schedule in this poll.
    pub fn ticks(self) -> u64 {
        self.ticks
    }

    /// Whether the host was asked to draw, regardless of its response.
    pub fn draw_requested(self) -> bool {
        self.feedback.is_some()
    }

    /// `None` means no request, unlike `Some(NotSubmitted)`.
    pub fn feedback(self) -> Option<DrawFeedback> {
        self.feedback
    }

    /// Earliest absolute timer deadline. `None` means wait for an external
    /// event; a deadline beyond `Duration::MAX` is also unrepresentable.
    pub fn next_wake(self) -> Option<Duration> {
        self.next_wake
    }
}

/// Failed or rejected poll. No draw callback runs on an error.
#[derive(Debug, PartialEq, Eq)]
pub enum RunError<P, E> {
    /// The timestamp precedes the last accepted one; nothing was changed.
    TimeReversed {
        /// Last accepted timestamp, initially the constructor's epoch.
        previous: Duration,
        /// Rejected timestamp.
        supplied: Duration,
    },
    /// A system failed during a batch. Its writes are not rolled back.
    System {
        /// Successful passes before the failing one in this poll.
        completed: u64,
        /// Phase, system name and original error.
        error: SystemError<P, E>,
    },
    /// Repair the world and call [`EngineRunner::recover`] first.
    Halted,
}

impl<P: fmt::Debug, E: fmt::Display> fmt::Display for RunError<P, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimeReversed { previous, supplied } => {
                write!(f, "time moved backwards from {previous:?} to {supplied:?}")
            }
            Self::System { completed, error } => write!(f, "after {completed} ticks: {error}"),
            Self::Halted => f.write_str("runner halted after a system failure"),
        }
    }
}

impl<P: fmt::Debug + 'static, E: Error + 'static> Error for RunError<P, E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::System { error, .. } => Some(error),
            _ => None,
        }
    }
}

enum Simulation {
    Running(u64),
    Sleeping(u64),
    Halted,
}

/// Owns one world and its pre-registered serial schedule. The caller supplies
/// timestamps, delivers events, performs any drawing and waits between polls.
pub struct EngineRunner<P, W, E> {
    world: W,
    schedule: Schedule<P, W, E>,
    last: Duration,
    simulation: Simulation,
    surface: Surface,
}

impl<P: Copy + Eq, W, E> EngineRunner<P, W, E> {
    /// Start measuring simulation time at `epoch` with the core rounding bias.
    pub fn new(epoch: Duration, world: W, schedule: Schedule<P, W, E>) -> Self {
        Self {
            world,
            schedule,
            last: epoch,
            simulation: Simulation::Running(clock::INITIAL_CREDIT),
            surface: Surface::Cold,
        }
    }

    /// Inspect the current world, including any writes before a system error.
    pub fn world(&self) -> &W {
        &self.world
    }

    /// Deliver inputs, update resources or repair partially applied writes.
    pub fn world_mut(&mut self) -> &mut W {
        &mut self.world
    }

    /// Leave a failure halt, discarding the interrupted batch and its fractional
    /// credit. The next accepted poll sets a fresh baseline without catch-up.
    /// Returns false without changing anything if the runner was not halted.
    pub fn recover(&mut self) -> bool {
        if !matches!(self.simulation, Simulation::Halted) {
            return false;
        }
        self.simulation = Simulation::Sleeping(clock::INITIAL_CREDIT);
        true
    }

    /// Run due ticks, then ask for at most one draw of the resulting world.
    /// Equal timestamps are allowed. Intervals touching a sleeping policy are
    /// not simulated. Otherwise the elapsed time is capped at `MAX_STEPS` ticks
    /// before accumulation, so a long stall leaves no whole ticks in reserve.
    /// A system error halts the runner before processing the wake event.
    pub fn advance(
        &mut self,
        now: Duration,
        policy: WakePolicy,
        event: WakeEvent,
        draw: impl FnOnce(&W) -> DrawFeedback,
    ) -> Result<Frame, RunError<P, E>> {
        let (mut credit, active) = match self.simulation {
            Simulation::Running(c) => (c, true),
            Simulation::Sleeping(c) => (c, false),
            Simulation::Halted => return Err(RunError::Halted),
        };
        let delta = now.checked_sub(self.last).ok_or(RunError::TimeReversed {
            previous: self.last,
            supplied: now,
        })?;
        self.last = now;
        let mut ticks = 0;
        let mut next_tick = None;
        if policy.simulates() {
            if active {
                ticks = accumulate_bounded(&mut credit, delta);
                // Remain halted on the first error, including a caught unwind.
                self.simulation = Simulation::Halted;
                for completed in 0..ticks {
                    self.schedule
                        .run(&mut self.world)
                        .map_err(|error| RunError::System { completed, error })?;
                    credit = clock::consume(credit).expect("accumulate funded every pass");
                }
            }
            self.simulation = Simulation::Running(credit);
            next_tick = now.checked_add(tick_delay(credit));
        } else {
            self.simulation = Simulation::Sleeping(credit);
        }
        let feedback = self
            .surface
            .poll(now, policy, event, ticks != 0, || draw(&self.world));
        let next_wake = next_tick
            .into_iter()
            .chain(self.surface.deadline(policy))
            .min();
        Ok(Frame {
            ticks,
            feedback,
            next_wake,
        })
    }
}

fn accumulate_bounded(credit: &mut u64, delta: Duration) -> u64 {
    let allowed = delta.min(clock::elapsed(clock::MAX_STEPS));
    clock::accumulate(credit, allowed.as_nanos() as u64)
}

fn tick_delay(credit: u64) -> Duration {
    let ns = (clock::SECOND - credit).div_ceil(u64::from(clock::HZ));
    Duration::from_nanos(ns)
}

#[cfg(kani)]
fn fraction() -> u32 {
    kani::any::<u32>().min(clock::SECOND as u32 - 1)
}

#[cfg(kani)]
#[kani::proof]
fn bounded_batch() {
    use clock::{MAX_STEPS, SECOND};
    let delta = Duration::new(kani::any(), fraction());
    let initial = u64::from(fraction());
    let mut credit = initial;
    let steps = accumulate_bounded(&mut credit, delta);
    assert!(steps <= MAX_STEPS);
    let left = credit - steps * SECOND;
    assert!(left < SECOND);
    if delta >= clock::elapsed(MAX_STEPS) {
        assert_eq!(steps, MAX_STEPS);
        assert_eq!(left, initial);
    }
    kani::cover!(steps == 0 && left == SECOND - 1);
    kani::cover!(delta == Duration::MAX && steps == MAX_STEPS);
    kani::cover!(steps > 0 && steps < MAX_STEPS && left == 0);
}

#[cfg(kani)]
#[kani::proof]
fn earliest_tick_deadline() {
    use clock::{HZ, SECOND};
    // Every possible remainder of a completed batch, independently of its history.
    let left = u64::from(fraction());
    let delay = tick_delay(left).as_nanos() as u64;
    assert!(delay > 0);
    assert!(left + (delay - 1) * u64::from(HZ) < SECOND);
    assert!(left + delay * u64::from(HZ) >= SECOND);
    kani::cover!(left == 0 && delay == 16_666_667);
    kani::cover!(delay == 1);
}
