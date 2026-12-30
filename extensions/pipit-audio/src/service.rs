//! Shared, immutable clips and a fixed pool of host-controlled playbacks.
#![forbid(unsafe_code)]
mod buses;
mod clips;
#[cfg(test)]
mod tests;

use crate::{BLOCK, Error, Frame, Gain, Pump, Queue};
pub use buses::BusId;
use buses::Buses;
pub use clips::{AudioClip, ClipBank, ClipId, LoopRegion};
use pipit_sdl::audio::BlockSource;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ServiceError {
    InvalidRate,
    InvalidPcm,
    InvalidLoop,
    InvalidClip,
    InvalidPlayback,
    InvalidGain,
    InvalidPosition,
    NoFreeVoice,
    IdExhausted,
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "audio service: {self:?}")
    }
}
impl std::error::Error for ServiceError {}

// One never-reused generation space across banks and services. Only issuing
// a handle touches this counter. Exhaustion never wraps.
fn generation() -> Result<u64, ServiceError> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| ServiceError::IdExhausted)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub struct PlaybackHandle {
    slot: usize,
    generation: u64,
}

enum Source {
    Clip {
        clip: AudioClip,
        end: usize,
        restart: Option<usize>,
    },
    #[cfg(feature = "vorbis")]
    Stream(crate::vorbis::MusicStream),
}

struct Voice {
    generation: u64,
    source: Source,
    bus: BusId,
    gain: f32,
    paused: bool,
    cursor: usize,
}

impl Voice {
    fn demand(&self, buses: &Buses) -> usize {
        if self.paused || self.gain == 0. {
            0
        } else {
            buses.audible_frames(self.bus)
        }
    }

    // Mix contiguous runs. A loop can wrap many times within one block.
    fn render(&self, output: &mut [[f64; 2]; BLOCK], buses: &Buses) -> usize {
        let limit = self.demand(buses);
        let steady = buses
            .steady_scale(self.bus)
            .map(|s| s * f64::from(self.gain));
        let mut mix = |i: usize, frame: Frame| {
            let scale = steady.unwrap_or_else(|| buses.scale(self.bus, i) * f64::from(self.gain));
            output[i][0] += f64::from(frame[0]) * scale;
            output[i][1] += f64::from(frame[1]) * scale;
        };
        let (clip, end, restart) = match &self.source {
            #[cfg(feature = "vorbis")]
            Source::Stream(stream) => return stream.preview(limit, mix),
            Source::Clip { clip, end, restart } => (clip, *end, *restart),
        };
        let mut offset = self.cursor;
        let mut count = 0;
        while count < limit {
            let run = (end - offset).min(limit - count);
            for &frame in &clip.frames()[offset..offset + run] {
                mix(count, frame);
                count += 1;
            }
            let Some(start) = restart else {
                break;
            };
            offset = start;
        }
        count
    }

    // Return the number of committed output frames and whether the slot ended.
    fn advance(&mut self, buses: &Buses) -> (usize, bool) {
        let frames = self.demand(buses);
        let (end, restart) = match &mut self.source {
            #[cfg(feature = "vorbis")]
            Source::Stream(stream) => {
                let (count, ended) = stream.advance();
                self.cursor = self.cursor.saturating_add(count);
                return (count, ended);
            }
            Source::Clip { end, restart, .. } => (*end, *restart),
        };
        let remaining = end - self.cursor;
        if remaining > frames {
            self.cursor += frames;
        } else if let Some(start) = restart {
            self.cursor = start + (frames - remaining) % (end - start);
        } else {
            return (remaining, true);
        }
        (frames, false)
    }
}

/// Holds a strong reference to each playing clip. Removing a clip from its
/// bank prevents new playbacks but does not invalidate live ones.
pub struct AudioService<const VOICES: usize> {
    focused: bool,
    buses: Buses,
    voices: [Option<Voice>; VOICES],
}

impl<const VOICES: usize> Default for AudioService<VOICES> {
    fn default() -> Self {
        Self {
            focused: true,
            buses: Buses::default(),
            voices: [const { None }; VOICES],
        }
    }
}

impl<const VOICES: usize> AudioService<VOICES> {
    /// Play the whole clip once, including any tail after a loop region.
    pub fn play(
        &mut self,
        bank: &ClipBank,
        clip: ClipId,
        bus: BusId,
    ) -> Result<PlaybackHandle, ServiceError> {
        self.start(bank, clip, bus, false)
    }

    /// Play from zero, then repeat the half-open region (default: whole clip).
    pub fn play_looped(
        &mut self,
        bank: &ClipBank,
        clip: ClipId,
        bus: BusId,
    ) -> Result<PlaybackHandle, ServiceError> {
        self.start(bank, clip, bus, true)
    }

    fn start(
        &mut self,
        bank: &ClipBank,
        id: ClipId,
        bus: BusId,
        repeat: bool,
    ) -> Result<PlaybackHandle, ServiceError> {
        let clip = bank.get(id).ok_or(ServiceError::InvalidClip)?;
        let region = clip.loop_region().filter(|_| repeat);
        self.insert(
            bus,
            Source::Clip {
                clip: clip.clone(),
                end: region.map_or(clip.frames().len(), |r| r.end_frame),
                restart: repeat.then(|| region.map_or(0, |r| r.start_frame)),
            },
        )
    }

    /// Attach a prewarmed, independently refilled stream to the music bus.
    /// Its position counts accepted output frames; seeking requires a new stream.
    #[cfg(feature = "vorbis")]
    pub fn play_music(
        &mut self,
        stream: crate::vorbis::MusicStream,
    ) -> Result<PlaybackHandle, ServiceError> {
        self.insert(BusId::Music, Source::Stream(stream))
    }

    fn insert(&mut self, bus: BusId, source: Source) -> Result<PlaybackHandle, ServiceError> {
        let on_bus = self
            .voices
            .iter()
            .flatten()
            .filter(|v| v.bus.index() == bus.index())
            .count();
        if on_bus >= self.buses.0[bus.index()].limit
            || self.active_voices() >= self.buses.0[0].limit
        {
            return Err(ServiceError::NoFreeVoice);
        }
        let slot = self
            .voices
            .iter()
            .position(Option::is_none)
            .ok_or(ServiceError::NoFreeVoice)?;
        let generation = generation()?;
        self.voices[slot] = Some(Voice {
            generation,
            source,
            bus,
            gain: 1.,
            paused: false,
            cursor: 0,
        });
        Ok(PlaybackHandle { slot, generation })
    }

    fn voice(&self, id: PlaybackHandle) -> Option<&Voice> {
        self.voices
            .get(id.slot)?
            .as_ref()
            .filter(|v| v.generation == id.generation)
    }

    fn edit(&mut self, id: PlaybackHandle) -> Result<&mut Voice, ServiceError> {
        self.voices
            .get_mut(id.slot)
            .and_then(Option::as_mut)
            .filter(|v| v.generation == id.generation)
            .ok_or(ServiceError::InvalidPlayback)
    }

    pub fn pause(&mut self, id: PlaybackHandle) -> Result<(), ServiceError> {
        self.edit(id)?.paused = true;
        Ok(())
    }
    pub fn resume(&mut self, id: PlaybackHandle) -> Result<(), ServiceError> {
        self.edit(id)?.paused = false;
        Ok(())
    }
    pub fn stop(&mut self, id: PlaybackHandle) -> Result<(), ServiceError> {
        self.edit(id)?;
        self.voices[id.slot] = None;
        Ok(())
    }
    pub fn stop_all(&mut self) {
        self.voices.fill_with(|| None);
    }
    pub fn seek(&mut self, id: PlaybackHandle, frame: usize) -> Result<(), ServiceError> {
        let voice = self.edit(id)?;
        match voice.source {
            Source::Clip { end, .. } if frame < end => voice.cursor = frame,
            _ => return Err(ServiceError::InvalidPosition),
        }
        Ok(())
    }
    pub fn position(&self, id: PlaybackHandle) -> Option<usize> {
        self.voice(id).map(|v| v.cursor)
    }
    pub fn set_gain(&mut self, id: PlaybackHandle, gain: f32) -> Result<(), ServiceError> {
        self.edit(id)?.gain = validate_gain(gain)?;
        Ok(())
    }
    pub fn set_bus_gain(&mut self, bus: BusId, gain: f32) -> Result<(), ServiceError> {
        self.fade_bus(bus, gain, 0)
    }
    /// Linear ramp from the current gain, in committed output frames.
    pub fn fade_bus(&mut self, bus: BusId, gain: f32, frames: usize) -> Result<(), ServiceError> {
        self.buses.0[bus.index()].fade(gain, frames)
    }
    /// Independent attenuation in 0..=1; release to 1 without losing user gain.
    pub fn duck_bus(&mut self, bus: BusId, gain: f32, frames: usize) -> Result<(), ServiceError> {
        self.buses.0[bus.index()].duck(gain, frames)
    }
    /// Admission only (including muted/paused voices). Master caps the whole pool.
    pub fn set_bus_limit(&mut self, bus: BusId, limit: usize) {
        self.buses.0[bus.index()].limit = limit;
    }
    pub fn set_bus_muted(&mut self, bus: BusId, muted: bool) {
        self.buses.0[bus.index()].muted = muted;
    }
    /// Losing focus freezes playback and ramps without changing manual pauses.
    /// Discard the device queue separately if the queued tail should be cut.
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }
    /// Paused, muted and zero-gain playbacks retain their source positions.
    pub fn is_playing(&self, id: PlaybackHandle) -> bool {
        self.focused && self.voice(id).is_some_and(|v| v.demand(&self.buses) > 0)
    }
    /// Includes paused and muted voices, which still reserve slots.
    pub fn active_voices(&self) -> usize {
        self.voices.iter().flatten().count()
    }

    pub fn mix(&mut self, output: &mut [Frame; BLOCK]) -> usize {
        let frames = self.preview(output);
        self.advance();
        frames
    }

    /// Submit at most one block. Keep the same pump between ticks so it can
    /// apply backpressure, drain tails and recover failed writes.
    pub fn pump<Q: Queue>(&mut self, output: &mut Pump<Q>) -> Result<usize, Error> {
        output.tick_source(self)
    }

    /// Tick a host with optional audio. `None` means the device is absent,
    /// not temporarily backpressured: retire even voices not yet submitted.
    /// A write error on a present device remains retryable as in [`Self::pump`].
    pub fn pump_or_retire<Q: Queue>(
        &mut self,
        output: Option<&mut Pump<Q>>,
    ) -> Result<usize, Error> {
        if let Some(output) = output {
            return self.pump(output);
        }
        self.stop_all();
        Ok(0)
    }
}

fn validate_gain(gain: f32) -> Result<f32, ServiceError> {
    Gain::linear(gain)
        .map(|_| gain)
        .ok_or(ServiceError::InvalidGain)
}

impl<const VOICES: usize> BlockSource for AudioService<VOICES> {
    fn playing(&self) -> bool {
        self.focused
            && self
                .voices
                .iter()
                .flatten()
                .any(|v| v.demand(&self.buses) > 0)
    }

    fn preview(&self, output: &mut [Frame; BLOCK]) -> usize {
        // Widen before multiplication so even extreme finite gains can cancel.
        let mut sum = [[0.; 2]; BLOCK];
        let mut count = 0;
        if self.focused {
            for voice in self.voices.iter().flatten() {
                count = count.max(voice.render(&mut sum, &self.buses));
            }
        }
        for (dst, stereo) in output[..count].iter_mut().zip(&sum) {
            *dst = stereo.map(|sample| sample.clamp(-1., 1.) as f32);
        }
        output[count..].fill([0.; 2]);
        count
    }

    fn advance(&mut self) {
        if !self.focused {
            return;
        }
        let mut count = 0;
        for slot in &mut self.voices {
            if let Some(voice) = slot {
                let (frames, ended) = voice.advance(&self.buses);
                count = count.max(frames);
                if ended {
                    *slot = None;
                }
            }
        }
        self.buses.advance(count);
    }
}
