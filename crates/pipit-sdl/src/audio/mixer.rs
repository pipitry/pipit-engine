use super::{BLOCK, BlockSource, Frame};
use std::sync::atomic::{AtomicU64, Ordering};

/// Nonnegative, finite linear gain. Zero mutes without losing the cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volume(f32);

impl Volume {
    pub const UNITY: Self = Self(1.0);
    pub const MUTED: Self = Self(0.0);

    pub fn linear(gain: f32) -> Option<Self> {
        (gain.is_finite() && gain >= 0.).then_some(Self(gain))
    }
}

/// Identifies a single playback, never its reusable slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceId(u64);

struct Voice<'a> {
    id: VoiceId,
    frames: &'a [Frame],
    position: usize,
    volume: Volume,
    paused: bool,
}

impl Voice<'_> {
    fn playing(&self) -> bool {
        !self.paused && self.volume != Volume::MUTED
    }
}

/// Bounded, borrowed PCM. Neither mixing nor replacement allocates.
///
/// ```compile_fail,E0597
/// use pipit_sdl::audio::{Mixer, Volume};
/// let mut mixer = Mixer::<2>::default();
/// {
///     let clip = vec![[0.25, -0.25]; 64];
///     mixer.play(&clip, 0, Volume::UNITY, false).unwrap();
/// }
/// mixer.live(); // the clip must outlive playback
/// ```
pub struct Mixer<'a, const N: usize> {
    slots: [Option<Voice<'a>>; N],
}

impl<const N: usize> Default for Mixer<'_, N> {
    fn default() -> Self {
        Self {
            slots: [const { None }; N],
        }
    }
}

impl<'a, const N: usize> Mixer<'a, N> {
    /// Offset is in stereo frames. Reject empty tails and full mixers.
    pub fn play(
        &mut self,
        frames: &'a [Frame],
        offset: usize,
        volume: Volume,
        paused: bool,
    ) -> Option<VoiceId> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if offset >= frames.len() {
            return None;
        }
        let slot = self.slots.iter_mut().find(|s| s.is_none())?;
        let id = VoiceId(
            NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .ok()?,
        );
        *slot = Some(Voice {
            id,
            frames,
            position: offset,
            volume,
            paused,
        });
        Some(id)
    }

    pub fn live(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    pub fn position(&self, id: VoiceId) -> Option<usize> {
        self.slots
            .iter()
            .flatten()
            .find(|v| v.id == id)
            .map(|v| v.position)
    }

    fn slot(&mut self, id: VoiceId) -> Option<&mut Option<Voice<'a>>> {
        self.slots
            .iter_mut()
            .find(|s| s.as_ref().is_some_and(|v| v.id == id))
    }

    pub fn set_paused(&mut self, id: VoiceId, paused: bool) -> Option<()> {
        self.slot(id)?.as_mut()?.paused = paused;
        Some(())
    }

    pub fn set_volume(&mut self, id: VoiceId, volume: Volume) -> Option<()> {
        self.slot(id)?.as_mut()?.volume = volume;
        Some(())
    }

    pub fn retire(&mut self, id: VoiceId) -> Option<()> {
        self.slot(id)?.take()?;
        Some(())
    }

    pub fn playing(&self) -> bool {
        self.slots.iter().flatten().any(Voice::playing)
    }

    /// Returns the valid prefix, clearing the rest of the block.
    pub fn mix(&mut self, output: &mut [Frame; BLOCK]) -> usize {
        let count = self.preview(output);
        self.advance();
        count
    }
}

impl<const N: usize> BlockSource for Mixer<'_, N> {
    fn playing(&self) -> bool {
        self.playing()
    }

    // Render before committing cursors: a failed put must not retire a voice.
    fn preview(&self, output: &mut [Frame; BLOCK]) -> usize {
        output.fill([0.; 2]);
        let mut count = 0;
        for v in self.slots.iter().flatten().filter(|v| v.playing()) {
            let tail = &v.frames[v.position..];
            count = count.max(tail.len().min(BLOCK));
            for (dst, src) in output.iter_mut().zip(tail) {
                for (sample, input) in dst.iter_mut().zip(src) {
                    if input.is_finite() {
                        *sample += input * v.volume.0;
                    }
                }
            }
        }
        for sample in output[..count].as_flattened_mut() {
            *sample = if sample.is_nan() {
                0.
            } else {
                sample.clamp(-1., 1.)
            };
        }
        count
    }

    fn advance(&mut self) {
        for slot in &mut self.slots {
            if let Some(v) = slot
                && v.playing()
            {
                v.position += BLOCK.min(v.frames.len() - v.position);
                if v.position == v.frames.len() {
                    *slot = None;
                }
            }
        }
    }
}
