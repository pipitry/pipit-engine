//! Off-thread Vorbis decoding. Only the consumer half of a music ring enters
//! the audio service; no file I/O, packet decode or resampling in the mixer.
#![forbid(unsafe_code)]

mod ring;
use crate::{Frame, RATE, service::AudioClip};
use lewton::inside_ogg::OggStreamReader;
pub use ring::{MusicDecoder, MusicStream};
use std::{
    io::{self, Cursor},
    sync::Arc,
};

fn invalid(detail: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail)
}

/// One logical Vorbis stream. Frame counts always refer to the *source* rate,
/// not interleaved samples, output frames or the padded end of a codec packet.
#[derive(Clone)]
pub struct VorbisSegment {
    bytes: Arc<[u8]>,
    frames: u64,
    rate: u32,
}

impl VorbisSegment {
    pub fn new(bytes: Arc<[u8]>, trim: Option<u64>) -> io::Result<Self> {
        compressed_budget(&bytes)?;
        let end = end_granule(&bytes)?;
        let frames = trim.unwrap_or(end);
        if frames == 0 || frames > end {
            return Err(invalid("invalid source frame count"));
        }
        let reader = open(bytes.clone())?;
        let rate = reader.ident_hdr.audio_sample_rate;
        if !(8000..=96000).contains(&rate) || !matches!(reader.ident_hdr.audio_channels, 1 | 2) {
            return Err(invalid("expected mono/stereo Vorbis at 8–96 kHz"));
        }
        Ok(Self {
            bytes,
            frames,
            rate,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    pub fn source_frames(&self) -> u64 {
        self.frames
    }
}

fn compressed_budget(bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > 64 << 20 {
        return Err(invalid("compressed Vorbis exceeds 64 MiB"));
    }
    Ok(())
}

// Ogg uses the non-reflected CRC-32 with initial and final values of zero.
// Validate even pages beyond a short trim: the decoder may never read them.
fn checksum(page: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < table.len() {
            let mut v = (i as u32) << 24;
            let mut bit = 0;
            while bit < 8 {
                v = (v << 1) ^ if v >> 31 == 0 { 0 } else { 0x04c11db7 };
                bit += 1;
            }
            table[i] = v;
            i += 1;
        }
        table
    };
    let mut crc = 0_u32;
    for (i, &byte) in page.iter().enumerate() {
        let byte = if (22..26).contains(&i) { 0 } else { byte };
        crc = (crc << 8) ^ TABLE[((crc >> 24) as u8 ^ byte) as usize];
    }
    crc
}

// Lewton trims the last packet relative to a *previous audio page*. For short
// files that page need not exist. Read the exact EOS count independently; do
// not mistake EOF on a truncated page boundary for a valid loop point.
fn end_granule(mut bytes: &[u8]) -> io::Result<u64> {
    let mut serial = None;
    let mut sequence = 0;
    let (mut packet_bytes, mut packet_pages) = (0, 0);
    let mut granule = 0;
    while let Some(header) = bytes.first_chunk::<27>() {
        let flags = header[5];
        if &header[..5] != b"OggS\0"
            || flags & !7 != 0
            || (flags & 2 != 0) != serial.is_none()
            || header[26] == 0
            || (flags & 1 != 0) != (packet_pages != 0)
            || *serial.get_or_insert(&header[14..18]) != &header[14..18]
            || header[18..22] != u32::to_le_bytes(sequence)
        {
            return Err(invalid("invalid or chained Ogg stream"));
        }
        sequence = sequence.wrapping_add(1);
        let start = 27 + usize::from(header[26]);
        let lacing = bytes
            .get(27..start)
            .ok_or_else(|| invalid("short Ogg lacing"))?;
        let mut size = start;
        let mut completed_on_page = false;
        for (i, &len) in lacing.iter().enumerate() {
            if i == 0 || packet_pages == 0 {
                packet_pages += 1;
            }
            size += usize::from(len);
            packet_bytes += usize::from(len);
            if packet_bytes > 1 << 20 || packet_pages > 64 {
                return Err(invalid("Ogg packet exceeds 1 MiB or 64 pages"));
            }
            if len != 255 {
                completed_on_page = true;
                (packet_bytes, packet_pages) = (0, 0);
            }
        }
        let (raw, rest) = bytes
            .split_at_checked(size)
            .ok_or_else(|| invalid("short Ogg page"))?;
        if header[22..26] != checksum(raw).to_le_bytes() {
            return Err(invalid("invalid Ogg page checksum"));
        }
        bytes = rest;
        let page = u64::from_le_bytes(header[6..14].try_into().unwrap());
        // The position belongs to the last completed packet, even when
        // another packet starts here and continues on the next page.
        if completed_on_page != (page != u64::MAX) {
            return Err(invalid("granule disagrees with Ogg lacing"));
        }
        if completed_on_page {
            if page < granule || page > i64::MAX as u64 {
                return Err(invalid("invalid Ogg granule order"));
            }
            granule = page;
        }
        if flags & 4 != 0 {
            if packet_pages != 0 || !bytes.is_empty() || page == u64::MAX {
                return Err(invalid("invalid Ogg end page"));
            }
            return Ok(page);
        }
    }
    Err(invalid("missing Ogg end page"))
}

type Reader = OggStreamReader<Cursor<Arc<[u8]>>>;

fn open(bytes: Arc<[u8]>) -> io::Result<Reader> {
    OggStreamReader::new(Cursor::new(bytes)).map_err(|_| invalid("invalid Vorbis headers"))
}

struct Packets {
    reader: Reader,
    channels: Vec<Vec<f32>>,
    index: usize,
    remaining: u64,
}

impl Packets {
    fn new(segment: &VorbisSegment) -> io::Result<Self> {
        Ok(Self {
            reader: open(segment.bytes.clone())?,
            channels: Vec::new(),
            index: 0,
            remaining: segment.frames,
        })
    }

    fn frame(&mut self) -> io::Result<Frame> {
        while self
            .channels
            .first()
            .is_none_or(|ch| self.index == ch.len())
        {
            self.channels = self
                .reader
                .read_dec_packet_generic()
                .map_err(|_| invalid("invalid Vorbis packet"))?
                .ok_or_else(|| invalid("Vorbis ended before declared frame count"))?;
            self.index = 0;
        }
        let left = self.channels[0][self.index];
        let right = self.channels.get(1).map_or(left, |ch| ch[self.index]);
        if !left.is_finite() || !right.is_finite() {
            return Err(invalid("non-finite Vorbis sample"));
        }
        self.index += 1;
        self.remaining -= 1;
        Ok([left, right])
    }
}

// An integer clock shared by every rate, including RATE. Never round a
// segment duration to output frames, even after millions of repeats.
fn clock_rate(clock: u64, rate: u64) -> io::Result<u64> {
    let (mut a, mut b) = (clock, rate);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    (clock / a)
        .checked_mul(rate)
        .ok_or_else(|| invalid("too many distinct sample rates"))
}

#[derive(Clone, Copy)]
struct Sample {
    frame: Frame,
    ticks: u64,
}

struct Sequence {
    segments: Vec<VorbisSegment>,
    repeat: bool,
    current: usize,
    input: Packets,
    clock: u64,
}

impl Sequence {
    fn next(&mut self) -> io::Result<Option<Sample>> {
        if self.input.remaining == 0 {
            if self.current + 1 < self.segments.len() {
                self.current += 1;
            } else if !self.repeat {
                return Ok(None);
            }
            self.input = Packets::new(&self.segments[self.current])?;
        }
        Ok(Some(Sample {
            frame: self.input.frame()?,
            ticks: self.clock / u64::from(self.segments[self.current].rate),
        }))
    }
}

struct Resampler {
    source: Sequence,
    left: Sample,
    right: Option<Sample>,
    phase: u64,
}

impl Resampler {
    fn new(segments: Vec<VorbisSegment>, repeat: bool) -> io::Result<Self> {
        let first = segments.first().ok_or_else(|| invalid("empty playlist"))?;
        let input = Packets::new(first)?;
        let clock = segments
            .iter()
            .try_fold(RATE as u64, |clock, s| clock_rate(clock, s.rate.into()))?;
        let mut source = Sequence {
            segments,
            repeat,
            current: 0,
            input,
            clock,
        };
        let left = source
            .next()?
            .ok_or_else(|| invalid("empty Vorbis stream"))?;
        let right = source.next()?;
        Ok(Self {
            source,
            left,
            right,
            phase: 0,
        })
    }

    fn frame(&mut self) -> io::Result<Frame> {
        while self.phase >= self.left.ticks {
            self.phase -= self.left.ticks;
            self.left = self.right.ok_or_else(|| invalid("resampling past end"))?;
            self.right = self.source.next()?;
        }
        let a = self.left.frame;
        let b = self.right.unwrap_or(self.left).frame;
        let t = self.phase as f64 / self.left.ticks as f64;
        // Both addends are at most clock/8000. Hold the last sample only at
        // finite EOF; for music, `right` is already from the following segment.
        self.phase += self.source.clock / RATE as u64;
        Ok(std::array::from_fn(|i| {
            (f64::from(a[i]) * (1. - t) + f64::from(b[i]) * t) as f32
        }))
    }
}

impl AudioClip {
    /// Load a finite short sound, rounding the resulting duration up to the
    /// next output frame. Use the bounded music decoder for longer content.
    pub fn from_vorbis(bytes: &[u8], trim: Option<u64>) -> io::Result<Self> {
        compressed_budget(bytes)?;
        let segment = VorbisSegment::new(bytes.into(), trim)?;
        let frames = (u128::from(segment.frames) * RATE as u128).div_ceil(segment.rate.into());
        if frames > 600 * RATE as u128 {
            return Err(invalid("short sound exceeds ten minutes"));
        }
        let mut decoder = Resampler::new(vec![segment], false)?;
        let mut pcm = Vec::new();
        for _ in 0..frames {
            pcm.push(decoder.frame()?);
        }
        Self::new(pcm.into(), RATE, None).map_err(|_| invalid("invalid decoded PCM"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fatal_decode_retires_voice_while_worker_is_still_owned() {
        use crate::{BLOCK, service::AudioService};
        let bytes = include_str!("../tests/data/22050.ogg.hex")
            .lines()
            .flat_map(|line| {
                (0..line.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
            })
            .collect::<Arc<[u8]>>();
        let mut segment = VorbisSegment::new(bytes, None).unwrap();
        // Emulate a structurally valid source claiming more frames than it decodes.
        segment.frames = 100_000;
        let (mut producer, stream) = MusicDecoder::new(vec![segment], 48_000).unwrap();
        let mut service = AudioService::<1>::default();
        service.play_music(stream).unwrap();
        assert_eq!(producer.refill(3).unwrap(), 3);
        assert!(producer.refill(48_000).is_err());
        assert_eq!(service.mix(&mut [[0.; 2]; BLOCK]), 3);
        assert_eq!(service.active_voices(), 0);
        assert!(!producer.connected());
        assert!(producer.refill(1).is_err());
    }

    #[test]
    fn one_packet_cannot_span_unbounded_pages_or_bytes() {
        for (pages, segments) in [(64, 1), (65, 1), (18, 255)] {
            let mut data = Vec::new();
            for n in 0..pages {
                let mut header = [0; 27];
                header[..4].copy_from_slice(b"OggS");
                let last = n == pages - 1;
                header[5] = if n == 0 {
                    2
                } else if last {
                    5
                } else {
                    1
                };
                header[6..14].copy_from_slice(&if last { 1_u64 } else { u64::MAX }.to_le_bytes());
                header[18..22].copy_from_slice(&u32::to_le_bytes(n));
                header[26] = segments;
                let start = data.len();
                data.extend(header);
                data.extend(std::iter::repeat_n(255, segments.into()));
                if last {
                    *data.last_mut().unwrap() = 254;
                }
                data.resize(
                    data.len() + usize::from(segments) * 255 - usize::from(last),
                    0,
                );
                let crc = checksum(&data[start..]);
                data[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
            }
            if pages == 64 {
                assert_eq!(end_granule(&data).unwrap(), 1);
                continue;
            }
            assert_eq!(
                end_granule(&data).unwrap_err().to_string(),
                "Ogg packet exceeds 1 MiB or 64 pages"
            );
        }
    }
}
