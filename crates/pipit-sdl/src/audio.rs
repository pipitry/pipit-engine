//! Bounded stereo mixer and demand-driven playback, independent of SDL.
mod mixer;
#[cfg(feature = "audio")]
mod native;
#[cfg(test)]
mod tests;

use crate::Error;
pub use mixer::{Mixer, VoiceId, Volume};
#[cfg(feature = "audio")]
pub use native::Stream;

pub type Frame = [f32; 2];
pub const RATE: i32 = 48_000;
pub const BLOCK: usize = 256;
pub const LOW: usize = 2 * BLOCK;
pub const HIGH: usize = LOW + BLOCK;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    /// Untrusted queue. Must pause and clear before further use.
    Discard,
    /// Running; refill only at or below the low watermark.
    Stream,
    /// Flushed and still running until the last queued input is consumed.
    Drain,
    /// Empty and paused. No device calls until playback is requested.
    Idle,
}

/// Owned playback endpoint. Counts are input frames, never output bytes.
/// Only the pump writes. The consumer may decrease the depth asynchronously.
/// Implementations must release the endpoint (including pending data) on drop.
pub trait Queue {
    fn queued(&self) -> Result<usize, Error>;
    fn put(&mut self, frames: &[Frame]) -> Result<(), Error>;
    fn flush(&mut self) -> Result<(), Error>;
    fn pause(&mut self) -> Result<(), Error>;
    fn resume(&mut self) -> Result<(), Error>;
    fn clear(&mut self) -> Result<(), Error>;
}

/// Statically dispatched source for [`Pump::tick_source`]. Preview must not
/// consume input: the pump commits only after a successful write/resume or
/// when deliberately skipping a silent block.
pub trait BlockSource {
    fn playing(&self) -> bool;
    /// Fill and return a valid prefix of at most `BLOCK` frames.
    fn preview(&self, output: &mut [Frame; BLOCK]) -> usize;
    fn advance(&mut self);
}

/// One exclusive producer. A pump never waits for the device or spins on silence.
pub struct Pump<Q> {
    queue: Q,
    state: State,
}

impl<Q: Queue> Pump<Q> {
    pub fn new(queue: Q) -> Self {
        Self {
            queue,
            state: State::Discard,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Invalidate immediately. The next tick must re-establish a clean queue.
    pub fn discard(&mut self) -> Result<(), Error> {
        self.state = State::Discard;
        self.queue.pause()?;
        self.queue.clear()
    }

    /// Submit at most one block. Call again while the result is nonzero to
    /// prime the device. Keep ticking through Drain, even with no live voices.
    pub fn tick<const N: usize>(&mut self, mixer: &mut Mixer<'_, N>) -> Result<usize, Error> {
        self.tick_source(mixer)
    }

    /// Same watermarks, discard/retry and drain semantics for custom sources.
    pub fn tick_source(&mut self, mixer: &mut impl BlockSource) -> Result<usize, Error> {
        let result = self.step(mixer);
        if result.is_err() {
            self.state = State::Discard;
        }
        result
    }

    fn step(&mut self, mixer: &mut impl BlockSource) -> Result<usize, Error> {
        use State::*;
        if self.state == Discard {
            self.discard()?;
            self.state = Idle;
        }
        let playing = mixer.playing();
        if self.state == Idle && !playing {
            return Ok(0);
        }
        let queued = self.queue.queued()?;
        if queued > HIGH || (self.state == Idle && queued != 0) {
            return Err(Error::Driver {
                operation: "audio queue",
                detail: "unexpected input depth".into(),
            });
        }
        if playing {
            if queued > LOW {
                // Demand alone does not invalidate a previously flushed tail.
                return Ok(0);
            }
            let mut block = [[0.; 2]; BLOCK];
            let count = mixer.preview(&mut block);
            let frames = block.get(..count).ok_or(Error::InvalidLimits)?;
            if frames.iter().any(|&f| f != [0.; 2]) {
                self.queue.put(frames)?;
                if self.state == Idle {
                    self.queue.resume()?;
                }
                mixer.advance();
                self.state = Stream;
                return Ok(count);
            }
            // A fully silent or cancelled block consumes one source block,
            // not a device write. Never scan unbounded runs of silence.
            mixer.advance();
        }
        match self.state {
            Stream => {
                self.queue.flush()?;
                self.state = Drain;
            }
            Drain if queued == 0 => {
                self.queue.pause()?;
                self.state = Idle;
            }
            _ => {}
        }
        Ok(0)
    }
}
