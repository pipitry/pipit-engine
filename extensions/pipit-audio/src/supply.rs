//! Device supply runs on the queue owner, independently of visual frames.
//! Schedule the next wake from the **start** of each call, even on static screens.
#![forbid(unsafe_code)]

use crate::{BLOCK, Error, HIGH, Queue, RATE, State, service::AudioService};
use pipit_sdl::audio::BlockSource;
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct SupplyPolicy {
    high: usize,
    reserve: usize,
}

impl Default for SupplyPolicy {
    fn default() -> Self {
        Self {
            high: 12 * BLOCK,
            // Cover a 1024-frame device period plus 512 frames of wake jitter.
            reserve: 6 * BLOCK,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Supply {
    pub written: usize,
    /// The next block was atomically refused. Retry it at `wake_after`.
    pub backpressure: bool,
    /// `None` only when idle. A new play/resume/refocus must wake the owner.
    pub wake_after: Option<Duration>,
}

impl SupplyPolicy {
    /// `high` bounds both the queue depth and work per visit. `reserve` is the
    /// scheduling margin, in frames. Allow at least one block of hysteresis.
    pub fn new(high: usize, reserve: usize) -> Result<Self, Error> {
        if !(HIGH..=10 * RATE as usize).contains(&high) || !(BLOCK..high - BLOCK).contains(&reserve)
        {
            return Err(Error::InvalidLimits);
        }
        Ok(Self { high, reserve })
    }

    fn report(&self, written: usize, active: bool, depth: usize) -> Supply {
        let frames = depth.saturating_sub(self.reserve).max(BLOCK / 2);
        let wake_after =
            active.then(|| Duration::from_nanos(frames as u64 * 1_000_000_000 / RATE as u64));
        Supply {
            written,
            backpressure: false,
            wake_after,
        }
    }
}

/// Exclusive owner of a configurable-depth queue. Unlike the legacy pump,
/// submit silent blocks too: silence in a track has a precise duration.
pub struct BufferedOutput<Q> {
    queue: Q,
    policy: SupplyPolicy,
    state: State,
}

#[cfg(feature = "sdl")]
impl BufferedOutput<crate::Stream> {
    /// Open on the SDL main thread. Only send the decoder to a worker.
    pub fn open(policy: SupplyPolicy) -> Result<Self, Error> {
        Ok(Self::new(crate::Stream::open()?, policy))
    }
}

impl<Q: Queue> BufferedOutput<Q> {
    pub fn new(queue: Q, policy: SupplyPolicy) -> Self {
        Self {
            queue,
            policy,
            state: State::Discard,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn queued_frames(&self) -> Result<usize, Error> {
        self.queue.queued()
    }

    pub fn discard(&mut self) -> Result<(), Error> {
        self.state = State::Discard;
        self.queue.pause()?;
        self.queue.clear()?;
        self.state = State::Idle;
        Ok(())
    }

    /// Only `Full` from `Queue::put` guarantees a whole-block refusal. Other
    /// failures leave the endpoint untrusted until the next discard.
    pub fn feed<const N: usize>(&mut self, service: &mut AudioService<N>) -> Result<Supply, Error> {
        let result = self.fill(service);
        if result.is_err() {
            self.state = State::Discard;
        }
        result
    }

    fn fill(&mut self, service: &mut impl BlockSource) -> Result<Supply, Error> {
        if self.state == State::Discard {
            self.discard()?;
        }
        if self.state == State::Idle && !service.playing() {
            return Ok(self.policy.report(0, false, 0));
        }
        let initial = self.queue.queued()?;
        if initial > self.policy.high || (self.state == State::Idle && initial != 0) {
            return Err(Error::InvalidLimits);
        }
        let mut depth = initial;
        let mut block = [[0.; 2]; BLOCK];
        // Depth can only decrease concurrently. Account locally so a fast
        // consumer cannot turn one visit into an unbounded loop.
        while depth <= self.policy.high - BLOCK && service.playing() {
            let n = service.preview(&mut block);
            if n == 0 {
                // Commit the empty preview to retire disconnected streams.
                // Live but starved streams retain their cursor.
                service.advance();
                break;
            }
            match self.queue.put(&block[..n]) {
                Err(Error::Full) => {
                    // Use the minimum wake interval, not the high-water delay.
                    return Ok(Supply {
                        backpressure: true,
                        ..self.policy.report(depth - initial, true, 0)
                    });
                }
                result => result?,
            }
            if self.state == State::Idle {
                self.queue.resume()?;
            }
            service.advance();
            self.state = State::Stream;
            depth += n;
        }
        let demand = service.playing();
        if !demand && self.state == State::Stream {
            self.queue.flush()?;
            self.state = State::Drain;
        } else if self.state == State::Drain && depth == 0 {
            self.queue.pause()?;
            self.state = State::Idle;
        }
        Ok(self
            .policy
            .report(depth - initial, demand || self.state != State::Idle, depth))
    }
}
