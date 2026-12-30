//! Host-driven stereo playback. Native output is opt-in; no device is opened on import.
//! ```compile_fail,E0597
//! use pipit_audio::{Mixer, PlaybackSettings};
//! let mut mixer = Mixer::<1>::default();
//! {
//!     let clip = vec![[0.5, 0.5]; 256];
//!     PlaybackSettings::default().play(&mut mixer, &clip).unwrap();
//! }
//! mixer.live();
//! ```
#![cfg_attr(
    feature = "sdl",
    doc = r#"
```no_run
use pipit_audio::{Error, Mixer, PlaybackSettings, Pump, Stream};
let mut output: Pump<Stream> = Pump::open()?;
let mut mixer = Mixer::<4>::default();
PlaybackSettings::default().play(&mut mixer, &[[0.25, -0.25]; 256]).unwrap();
output.tick(&mut mixer)?;
# Ok::<(), Error>(())
```
"#
)]
pub use pipit_sdl::Error;
#[cfg(feature = "sdl")]
pub use pipit_sdl::audio::Stream;
pub use pipit_sdl::audio::{
    BLOCK, Frame, HIGH, LOW, Mixer, Pump, Queue, RATE, State, VoiceId, Volume as Gain,
};

pub mod service;
pub mod supply;
#[cfg(feature = "vorbis")]
pub mod vorbis;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Volume {
    Linear(f32),
}
impl Volume {
    pub const SILENT: Self = Self::Linear(0.0);
    pub fn to_linear(self) -> f32 {
        let Self::Linear(value) = self;
        value
    }

    /// Validate the host value before passing it to the bounded mixer.
    pub fn gain(self) -> Option<Gain> {
        Gain::linear(self.to_linear())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaybackSettings {
    pub volume: Volume,
    pub paused: bool,
    pub start_position: Option<std::time::Duration>,
}
impl PlaybackSettings {
    /// Despawn the voice entity when the source is exhausted.
    pub const DESPAWN: Self = Self {
        volume: Volume::Linear(1.0),
        paused: false,
        start_position: None,
    };
    pub fn with_volume(mut self, volume: Volume) -> Self {
        self.volume = volume;
        self
    }

    /// Start at the preceding whole input frame. Invalid gain, an empty tail
    /// or an exhausted voice budget leaves the mixer untouched.
    pub fn play<'a, const N: usize>(
        self,
        mixer: &mut Mixer<'a, N>,
        pcm: &'a [Frame],
    ) -> Option<VoiceId> {
        let nanos = self.start_position.unwrap_or_default().as_nanos();
        let offset = usize::try_from(nanos * RATE as u128 / 1_000_000_000).ok()?;
        mixer.play(pcm, offset, self.volume.gain()?, self.paused)
    }
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self::DESPAWN
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn playback_uses_input_frames_and_preserves_paused_cursor() {
        let pcm = [[0.5, -0.25]; 50];
        let mut mixer = Mixer::<1>::default();
        let settings = PlaybackSettings {
            volume: Volume::Linear(0.5),
            paused: true,
            start_position: Some(Duration::from_micros(1001)),
        };
        let id = settings.play(&mut mixer, &pcm).unwrap();
        assert!(settings.play(&mut mixer, &pcm).is_none());
        let mut block = [[0.; 2]; BLOCK];
        assert_eq!(mixer.mix(&mut block), 0);
        assert_eq!(mixer.position(id), Some(48));
        mixer.set_paused(id, false).unwrap();
        assert_eq!(mixer.mix(&mut block), 2);
        assert_eq!(block[1], [0.25, -0.125]);
        assert_eq!(mixer.live(), 0);
    }

    #[test]
    fn invalid_settings_do_not_allocate_a_voice() {
        let mut mixer = Mixer::<1>::default();
        let pcm = [[1.; 2]];
        let mut settings = PlaybackSettings::default();
        for gain in [-1., f32::NAN, f32::INFINITY] {
            assert!(
                settings
                    .with_volume(Volume::Linear(gain))
                    .play(&mut mixer, &pcm)
                    .is_none()
            );
        }
        settings.start_position = Some(Duration::MAX);
        assert!(settings.play(&mut mixer, &pcm).is_none());
        assert_eq!(mixer.live(), 0);
    }
}
