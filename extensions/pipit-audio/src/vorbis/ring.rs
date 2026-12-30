use super::{Resampler, VorbisSegment, invalid};
use crate::{BLOCK, Frame, RATE};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
};

// Exactly one writer and one reader, neither cloneable. Each owns its cursor.
// Release a batch only after writing it / accepting it at the output. Relaxed
// packed-frame accesses are bracketed by the acquire/release occupancy count.
struct Ring {
    frames: Box<[AtomicU64]>,
    ready: AtomicUsize,
    closed: AtomicBool,
}

/// Producer. Move this half to a worker. Packet reads and loop restarts may
/// allocate here, never on the consumer. Drop and replace on decode failure.
pub struct MusicDecoder {
    decoder: Resampler,
    ring: Arc<Ring>,
    write: usize,
    failed: bool,
    remaining: Option<u64>,
}

/// Consumer for `AudioService::play_music`. Dropping a playback never blocks
/// waiting for the worker. Refill does not invalidate an outstanding preview.
pub struct MusicStream {
    ring: Arc<Ring>,
    read: usize,
    previewed: AtomicUsize,
}

impl MusicDecoder {
    /// Play each segment in order, repeating the last forever. The ring is
    /// sized in output frames, from one block through ten seconds.
    pub fn new(segments: Vec<VorbisSegment>, capacity: usize) -> io::Result<(Self, MusicStream)> {
        Self::open(segments, capacity, true)
    }

    /// Play the entire sequence exactly once. Round up only at the end of
    /// the playlist and hold the last source sample during interpolation.
    pub fn finite(
        segments: Vec<VorbisSegment>,
        capacity: usize,
    ) -> io::Result<(Self, MusicStream)> {
        Self::open(segments, capacity, false)
    }

    fn open(
        segments: Vec<VorbisSegment>,
        capacity: usize,
        repeat: bool,
    ) -> io::Result<(Self, MusicStream)> {
        if !(BLOCK..=10 * RATE as usize).contains(&capacity) {
            return Err(invalid("invalid music ring capacity"));
        }
        let decoder = Resampler::new(segments, repeat)?;
        let remaining = if repeat {
            None
        } else {
            // Use the resampler's exact common clock, also for mixed rates.
            let clock = decoder.source.clock;
            let ticks = decoder
                .source
                .segments
                .iter()
                .try_fold(0u128, |total, s| {
                    total.checked_add(u128::from(s.frames) * u128::from(clock / u64::from(s.rate)))
                })
                .ok_or_else(|| invalid("playlist duration overflow"))?;
            let frames = ticks.div_ceil(u128::from(clock / RATE as u64));
            Some(u64::try_from(frames).map_err(|_| invalid("playlist too long"))?)
        };
        let ring = Arc::new(Ring {
            frames: (0..capacity).map(|_| AtomicU64::new(0)).collect(),
            ready: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
        });
        let stream = MusicStream {
            ring: ring.clone(),
            read: 0,
            previewed: AtomicUsize::new(0),
        };
        Ok((
            Self {
                decoder,
                ring,
                write: 0,
                failed: false,
                remaining,
            },
            stream,
        ))
    }

    pub fn capacity(&self) -> usize {
        self.ring.frames.len()
    }

    pub fn buffered_frames(&self) -> usize {
        self.ring.ready.load(Ordering::Acquire)
    }

    pub fn connected(&self) -> bool {
        self.remaining != Some(0) && Arc::strong_count(&self.ring) > 1
    }

    /// Fill at most `budget` free output frames. Use `capacity()` to prewarm.
    /// An error is terminal and never publishes a partially decoded batch.
    pub fn refill(&mut self, budget: usize) -> io::Result<usize> {
        if self.failed {
            return Err(invalid("music decoder has failed"));
        }
        let n = budget.min(self.capacity() - self.buffered_frames());
        let n = self.remaining.map_or(n, |left| left.min(n as u64) as usize);
        if n == 0 {
            return Ok(0);
        }
        self.failed = true;
        for _ in 0..n {
            let frame = self.decoder.frame().inspect_err(|_| {
                self.ring.closed.store(true, Ordering::Release);
            })?;
            let [l, r] = frame.map(f32::to_bits);
            let packed = (u64::from(l) << 32) | u64::from(r);
            self.ring.frames[self.write].store(packed, Ordering::Relaxed);
            self.write = (self.write + 1) % self.capacity();
        }
        self.ring.ready.fetch_add(n, Ordering::Release);
        if let Some(left) = &mut self.remaining {
            *left -= n as u64;
            if *left == 0 {
                self.ring.closed.store(true, Ordering::Release);
            }
        }
        self.failed = false;
        Ok(n)
    }
}

impl Drop for MusicDecoder {
    fn drop(&mut self) {
        self.ring.closed.store(true, Ordering::Release);
    }
}

impl MusicStream {
    pub(crate) fn preview(&self, count: usize, mut mix: impl FnMut(usize, Frame)) -> usize {
        // Never consume a fragment on starvation. Other voices may still
        // advance; remember this exact decision if a refill races the put.
        let closed = self.ring.closed.load(Ordering::Acquire);
        let ready = self.ring.ready.load(Ordering::Acquire);
        let frames = if closed {
            count.min(ready)
        } else if ready >= count {
            count
        } else {
            0
        };
        self.previewed.store(frames, Ordering::Relaxed);
        for i in 0..frames {
            let index = (self.read + i) % self.ring.frames.len();
            let bits = self.ring.frames[index].load(Ordering::Relaxed);
            mix(i, [(bits >> 32) as u32, bits as u32].map(f32::from_bits));
        }
        frames
    }

    pub(crate) fn advance(&mut self) -> (usize, bool) {
        let n = std::mem::take(self.previewed.get_mut());
        self.read = (self.read + n) % self.ring.frames.len();
        self.ring.ready.fetch_sub(n, Ordering::Release);
        // Acquire closure before testing occupancy: publication of the final
        // batch must be visible, even if it raced a starved preview.
        let ended = self.ring.closed.load(Ordering::Acquire)
            && self.ring.ready.load(Ordering::Acquire) == 0;
        (n, ended)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::AudioService;

    fn trimmed(rate: u32) -> VorbisSegment {
        // Retimestamp the identification packet and fix the BOS page CRC.
        let mut bytes: Vec<_> = include_str!("../../tests/data/44100.ogg.hex")
            .split_whitespace()
            .flat_map(|line| line.as_bytes().as_chunks::<2>().0)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        assert_eq!(&bytes[26..28], &[1, 30]);
        bytes[40..44].copy_from_slice(&rate.to_le_bytes());
        let crc = super::super::checksum(&bytes[..58]);
        bytes[22..26].copy_from_slice(&crc.to_le_bytes());
        VorbisSegment::new(bytes.into(), Some(1021)).unwrap()
    }

    #[test]
    fn finite_sequences_publish_the_exact_partial_tail_and_close() {
        for rate in [24000, 44100, 48000] {
            let segment = trimmed(rate);
            let mut packets = super::super::Packets::new(&segment).unwrap();
            let source: Vec<_> = (0..1021).map(|_| packets.frame().unwrap()).collect();
            for count in [1, 2] {
                let list = vec![segment.clone(); count];
                let pcm = source.repeat(count);
                let (mut decoder, stream) = MusicDecoder::finite(list, BLOCK + 43).unwrap();
                let mut service = AudioService::<1>::default();
                service.play_music(stream).unwrap();
                let length = (count * 1021 * RATE as usize).div_ceil(rate as usize);
                let mut frames = [[0.; 2]; BLOCK];
                for offset in (0..length).step_by(BLOCK) {
                    decoder.refill(BLOCK + 43).unwrap();
                    let n = service.mix(&mut frames);
                    assert_eq!(n, BLOCK.min(length - offset));
                    for (i, frame) in frames[..n].iter().enumerate() {
                        let t = (offset + i) * rate as usize;
                        let index = t / RATE as usize;
                        let frac = (t % RATE as usize) as f64 / f64::from(RATE);
                        let a = pcm[index];
                        let b = pcm.get(index + 1).unwrap_or(&a);
                        let expected = std::array::from_fn(|ch| {
                            (f64::from(a[ch]) * (1. - frac) + f64::from(b[ch]) * frac) as f32
                        });
                        assert_eq!(*frame, expected, "rate={rate} frame={}", offset + i);
                    }
                }
                assert_eq!(decoder.refill(BLOCK).unwrap(), 0);
                assert_eq!(decoder.buffered_frames(), 0);
                assert_eq!(service.active_voices(), 0);
            }
        }
    }
}
