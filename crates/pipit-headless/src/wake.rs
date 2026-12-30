use crate::clock;
use std::time::Duration;

/// Caller-selected work for this poll. A policy change is not a surface recovery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WakePolicy {
    /// Simulate at 60 Hz. Request an initial draw, then one per batch of ticks.
    Continuous,
    /// Simulate at 60 Hz without automatic drawing. Suitable for a headless host.
    Reactive,
    /// Freeze simulation and sleep indefinitely when clean.
    StaticSleep,
    /// Freeze simulation and probe the surface at most once a second absent urgent events.
    OccludedThrottle,
}

impl WakePolicy {
    pub(crate) fn simulates(self) -> bool {
        matches!(self, Self::Continuous | Self::Reactive)
    }
}

/// Highest-priority event since the previous poll. Ignore unfocused input
/// before coalescing; recovery takes priority over focused input, then dirt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WakeEvent {
    /// Timer or unsolicited poll, no new work.
    Idle,
    /// Ordinary invalidation. Remains pending across early polls.
    Dirty,
    /// An input event at the indicated focus state, not a focus change.
    Input {
        /// Unfocused input is treated exactly like `Idle` in all policies.
        focused: bool,
    },
    /// The host verified a newly usable surface, not just input or a redraw request.
    SurfaceRestored,
}

/// The host's actual result for a requested draw. Only `Presented` clears demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawFeedback {
    /// No work was submitted for the request.
    NotSubmitted,
    /// Work was submitted but no visible image resulted.
    SubmittedInvisible,
    /// The host reports a visible presentation.
    Presented,
}

// Floor rather than round: consecutive rounded 60 Hz timestamps can differ
// by either 16_666_666 or 16_666_667 ns. Tick deadlines still use exact credit.
const FRAME_GAP: Duration = Duration::from_nanos(clock::SECOND / clock::HZ as u64);
const RETRY: Duration = Duration::from_secs(1);

pub(crate) enum Surface {
    Cold,
    Presented(Duration),
    Pending(Duration), // time of the last presentation, not the last invalidation
    Failed(Duration),
}

impl Surface {
    pub(crate) fn deadline(&self, policy: WakePolicy) -> Option<Duration> {
        match *self {
            Self::Failed(at) => at.checked_add(RETRY),
            Self::Presented(at) | Self::Pending(at) if policy == WakePolicy::OccludedThrottle => {
                at.checked_add(RETRY)
            }
            Self::Pending(at) => at.checked_add(FRAME_GAP),
            Self::Cold | Self::Presented(_) => None,
        }
    }

    fn requested(
        &mut self,
        now: Duration,
        policy: WakePolicy,
        event: WakeEvent,
        ticked: bool,
    ) -> bool {
        if event == WakeEvent::SurfaceRestored {
            return true;
        }
        let dirty = event == WakeEvent::Dirty || (policy == WakePolicy::Continuous && ticked);
        match *self {
            Self::Failed(_) => {} // Only recovery above or the retry deadline can wake this.
            _ if matches!(event, WakeEvent::Input { focused: true }) => return true,
            Self::Cold => {
                return dirty
                    || matches!(
                        policy,
                        WakePolicy::Continuous | WakePolicy::OccludedThrottle
                    );
            }
            Self::Presented(at) if dirty => *self = Self::Pending(at),
            Self::Presented(_) | Self::Pending(_) => {}
        }
        self.deadline(policy).is_some_and(|at| at <= now)
    }

    // The callback is the request. Its return is the sole way to acknowledge
    // it; a stale, duplicate or unsolicited acknowledgement has no API.
    pub(crate) fn poll(
        &mut self,
        now: Duration,
        policy: WakePolicy,
        event: WakeEvent,
        ticked: bool,
        draw: impl FnOnce() -> DrawFeedback,
    ) -> Option<DrawFeedback> {
        if !self.requested(now, policy, event, ticked) {
            return None;
        }
        *self = Self::Failed(now);
        let feedback = draw();
        if feedback == DrawFeedback::Presented {
            *self = Self::Presented(now);
        }
        Some(feedback)
    }
}

#[cfg(kani)]
fn inputs() -> (WakePolicy, WakeEvent, DrawFeedback) {
    let policy = match kani::any::<u8>() % 4 {
        0 => WakePolicy::Continuous,
        1 => WakePolicy::Reactive,
        2 => WakePolicy::StaticSleep,
        _ => WakePolicy::OccludedThrottle,
    };
    let event = match kani::any::<u8>() % 4 {
        0 => WakeEvent::Idle,
        1 => WakeEvent::Dirty,
        2 => WakeEvent::Input {
            focused: kani::any(),
        },
        _ => WakeEvent::SurfaceRestored,
    };
    let feedback = match kani::any::<u8>() % 3 {
        0 => DrawFeedback::NotSubmitted,
        1 => DrawFeedback::SubmittedInvisible,
        _ => DrawFeedback::Presented,
    };
    (policy, event, feedback)
}

#[cfg(kani)]
fn monotonic_pair() -> (Duration, Duration) {
    let timestamp = || Duration::new(kani::any(), kani::any::<u32>().min(999_999_999));
    let previous = timestamp();
    (previous, timestamp().max(previous))
}

#[cfg(kani)]
#[kani::proof]
fn retry_precedes_input() {
    let (policy, event, feedback) = inputs();
    let (failed_at, now) = monotonic_pair();
    let age = now - failed_at;
    let mut surface = Surface::Failed(failed_at);
    let response = surface.poll(now, policy, event, kani::any(), || feedback);
    let early = age < Duration::from_secs(1);
    if early && event != WakeEvent::SurfaceRestored {
        assert!(response.is_none());
        assert!(matches!(surface, Surface::Failed(at) if at == failed_at));
    } else {
        assert_eq!(response, Some(feedback));
        if feedback == DrawFeedback::Presented {
            assert!(matches!(surface, Surface::Presented(at) if at == now));
        } else {
            assert!(matches!(surface, Surface::Failed(at) if at == now));
        }
    }
    kani::cover!(response.is_none() && matches!(event, WakeEvent::Input { focused: true }));
    kani::cover!(early && response == Some(DrawFeedback::Presented));
    kani::cover!(age == RETRY && response == Some(DrawFeedback::NotSubmitted));
    kani::cover!(!early && response == Some(DrawFeedback::SubmittedInvisible));
    kani::cover!(now == Duration::MAX && early && response.is_none());
}

#[cfg(kani)]
#[kani::proof]
fn ordinary_demand_is_paced() {
    let (policy, event, _) = inputs();
    let ticked = kani::any::<bool>() && policy.simulates();
    let (at, now) = monotonic_pair();
    let age = now - at;
    let pending = kani::any::<bool>();
    let mut surface = if pending {
        Surface::Pending(at)
    } else {
        Surface::Presented(at)
    };
    let draw = surface.requested(now, policy, event, ticked);
    let hidden = policy == WakePolicy::OccludedThrottle;
    let gap = if hidden { RETRY } else { FRAME_GAP };
    let demand = pending
        || hidden
        || event == WakeEvent::Dirty
        || (ticked && policy == WakePolicy::Continuous);
    let urgent = matches!(
        event,
        WakeEvent::SurfaceRestored | WakeEvent::Input { focused: true }
    );
    assert_eq!(draw, urgent || (demand && age >= gap));
    if !draw {
        let deadline = if demand { at.checked_add(gap) } else { None };
        assert_eq!(surface.deadline(policy), deadline);
    }
    kani::cover!(hidden && event == WakeEvent::Dirty && !draw);
    kani::cover!(hidden && age == gap && draw && !urgent);
    kani::cover!(policy == WakePolicy::StaticSleep && !demand && !draw);
    kani::cover!(ticked && age < gap && draw);
    kani::cover!(pending && !hidden && event == WakeEvent::Idle && age == gap && draw);
}
