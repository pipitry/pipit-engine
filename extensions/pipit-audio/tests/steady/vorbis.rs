use super::*;
use lewton::inside_ogg::OggStreamReader;
use pipit_audio::vorbis::{MusicDecoder, VorbisSegment};
use pipit_sdl::audio::BlockSource;
use std::{
    io::Cursor,
    sync::atomic::{AtomicUsize, Ordering},
};

// Original test tones encoded once with libsndfile (OGG | VORBIS, default
// quality), stored as text for source-only checkouts. f32 PCM for frame i,
// channel c: 0.24*cos(2*pi*cycles*(c+1)*i/n). (rate, channels, n, cycles):
// (22050,1,2207,10), (44100,2,4411,10), (48000,2,240000,500).
const MONO: &str = include_str!("../data/22050.ogg.hex");
const STEREO: &str = include_str!("../data/44100.ogg.hex");
const LONG: &str = include_str!("../data/48000.ogg.hex");

fn ogg(hex: &str) -> Arc<[u8]> {
    hex.lines()
        .flat_map(|line| {
            (0..line.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
        })
        .collect()
}

fn segment(data: &str) -> VorbisSegment {
    VorbisSegment::new(ogg(data), None).unwrap()
}

#[test]
fn finite_clips_trim_at_input_rate_and_share_pcm() {
    for (data, rate, len) in [
        (MONO, 22050, 2207),
        (STEREO, 44100, 4411),
        (LONG, 48000, 240000),
    ] {
        let bytes = ogg(data);
        let source = segment(data);
        assert_eq!(source.sample_rate(), rate);
        assert_eq!(source.source_frames(), len);
        let cut = AudioClip::from_vorbis(&bytes, Some(1021)).unwrap();
        let count = (1021 * RATE as u32).div_ceil(rate) as usize;
        assert_eq!(cut.frames().len(), count);
        let clone = cut.clone();
        assert!(std::ptr::eq(clone.frames(), cut.frames()));
        assert_eq!(cut.frames().iter().all(|[l, r]| l == r), rate == 22050);
        assert!(cut.frames().iter().any(|f| f[0] > 0.2));
        if rate < RATE as u32 {
            let full = AudioClip::from_vorbis(&bytes, None).unwrap();
            assert_eq!(
                full.frames().len(),
                (len * RATE as u64).div_ceil(rate.into()) as usize
            );
            assert_eq!(&full.frames()[..count - 3], &cut.frames()[..count - 3]);
        }
    }
}

#[test]
fn rejects_truncated_corrupt_empty_chained_and_overlong_input() {
    let bytes = ogg(MONO);
    for n in [0, 1, 26, 58, bytes.len() - 1] {
        assert!(AudioClip::from_vorbis(&bytes[..n], None).is_err());
    }
    for n in [0, 2208, u64::MAX] {
        assert!(AudioClip::from_vorbis(&bytes, Some(n)).is_err());
    }
    let mut bad = bytes.to_vec();
    *bad.last_mut().unwrap() ^= 1;
    assert!(AudioClip::from_vorbis(&bad, None).is_err());
    assert!(AudioClip::from_vorbis(&[&*bytes, &*bytes].concat(), None).is_err());
    assert!(MusicDecoder::new(Vec::new(), BLOCK).is_err());
    assert!(MusicDecoder::new(vec![segment(MONO)], BLOCK - 1).is_err());
    assert!(MusicDecoder::new(vec![segment(MONO)], usize::MAX).is_err());
}

// Independently decode both channels of the two small fixtures. Use
// absolute output time rather than the streaming accumulator as the oracle.
fn source_frames(data: &str, n: usize) -> Vec<Frame> {
    let mut reader = OggStreamReader::new(Cursor::new(ogg(data))).unwrap();
    let mut samples = Vec::new();
    while let Some(packet) = reader.read_dec_packet_generic::<Vec<Vec<f32>>>().unwrap() {
        samples.extend(
            packet[0]
                .iter()
                .zip(packet.last().unwrap())
                .map(|(&l, &r)| [l, r]),
        );
    }
    samples.truncate(n);
    samples
}

#[test]
fn fractional_intro_and_repeated_tail_are_sample_exact() {
    let intro = source_frames(MONO, 2207);
    let tail = source_frames(STEREO, 4411);
    let (mut worker, stream) =
        MusicDecoder::new(vec![segment(MONO), segment(STEREO)], 703).unwrap();
    let mut svc = AudioService::<1>::default();
    let h = svc.play_music(stream).unwrap();
    let mut block = [[0.; 2]; BLOCK];
    let mut previous = [0.24; 2];
    let mut max_jump = 0.0_f32;
    let mut seams = 0;
    for b in 0..420 {
        worker.refill(293).unwrap();
        assert!(worker.buffered_frames() <= 703);
        assert_eq!(svc.mix(&mut block), BLOCK);
        for (i, frame) in block.iter().enumerate() {
            let n = b * BLOCK + i;
            let clock = n * 147; // 7,056,000 ticks/sec, 160 per 44.1 kHz frame
            let (pcm, time, step) = if clock < intro.len() * 320 {
                (&intro, clock, 320)
            } else {
                (&tail, (clock - intro.len() * 320) % (tail.len() * 160), 160)
            };
            let j = time / step;
            let next = pcm.get(j + 1).copied().unwrap_or(tail[0]);
            let seam = n != 0 && time < 147;
            seams += usize::from(seam);
            for ch in 0..2 {
                let expected =
                    pcm[j][ch] + (next[ch] - pcm[j][ch]) * (time % step) as f32 / step as f32;
                assert!((frame[ch] - expected).abs() < 1e-6, "frame {n}");
                if seam {
                    assert!(frame[ch] > 0.15 && previous[ch] > 0.15);
                    max_jump = max_jump.max((frame[ch] - previous[ch]).abs());
                }
            }
            previous = *frame;
        }
    }
    println!("{seams} seams, maximum step {max_jump}");
    assert!(seams >= 20 && max_jump < 0.04);
    assert_eq!(svc.position(h), Some(420 * BLOCK));
}

#[test]
fn refill_never_commits_a_failed_or_starved_preview() {
    let (mut worker, stream) = MusicDecoder::new(vec![segment(LONG)], 4 * BLOCK).unwrap();
    assert!(worker.capacity() * 100 < 240000);
    let mut svc = AudioService::<1>::default();
    let h = svc.play_music(stream).unwrap();
    let mut block = [[0.; 2]; BLOCK];
    worker.refill(129).unwrap();
    assert_eq!(svc.preview(&mut block), 0);
    worker.refill(usize::MAX).unwrap();
    svc.advance();
    assert_eq!(worker.buffered_frames(), 4 * BLOCK);
    assert_eq!(worker.refill(1).unwrap(), 0);
    let endpoint = Endpoint::default();
    let mut pump = Pump::new(&endpoint);
    endpoint.fault.set(true);
    assert!(svc.pump(&mut pump).is_err());
    endpoint.fault.set(false);
    assert_eq!(svc.position(h), Some(0));
    assert_eq!(worker.buffered_frames(), 4 * BLOCK);
    svc.set_focused(false);
    assert_eq!(svc.mix(&mut block), 0);
    svc.set_focused(true);
    assert_eq!(svc.pump(&mut pump), Ok(BLOCK));
    endpoint.depth.set(LOW + 1);
    assert_eq!(svc.pump(&mut pump), Ok(0));
    assert_eq!(worker.buffered_frames(), 3 * BLOCK);
    assert_eq!(svc.position(h), Some(BLOCK));
    assert!(svc.seek(h, 0).is_err());
    svc.stop_all();
    assert!(!worker.connected());
    assert_eq!(svc.resume(h), Err(ServiceError::InvalidPlayback));
}

#[test]
fn steady_stream_plus_eight_effects() {
    let (mut worker, stream) =
        MusicDecoder::new(vec![segment(MONO), segment(LONG)], 16 * BLOCK).unwrap();
    let mut service = AudioService::<9>::default();
    let h = service.play_music(stream).unwrap();
    let mut bank = ClipBank::default();
    let sound = bank
        .insert(AudioClip::from_vorbis(&ogg(STEREO), None).unwrap())
        .unwrap();
    for _ in 0..8 {
        service.play_looped(&bank, sound, BusId::Effects).unwrap();
    }
    service.set_bus_gain(BusId::Effects, 0.1).unwrap();
    let endpoint = Endpoint {
        track_depth: true,
        ..Default::default()
    };
    let mut output = BufferedOutput::new(&endpoint, SupplyPolicy::default());
    let primed = worker.refill(worker.capacity()).unwrap();
    let initial = output.feed(&mut service).unwrap().written;
    assert_eq!(initial, 12 * BLOCK);
    let target = initial + 1000 * BLOCK;
    let produced = AtomicUsize::new(primed);
    std::thread::scope(|scope| {
        let sent = &produced;
        scope.spawn(|| {
            while worker.connected() && sent.load(Ordering::Relaxed) < target {
                let n = worker.refill(4 * BLOCK).unwrap();
                if n == 0 {
                    std::thread::yield_now();
                }
                sent.fetch_add(n, Ordering::Release);
            }
        });
        // Own the stream inside the scope so a failed assertion disconnects
        // the producer before the worker is joined.
        let mut svc = service;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        allocations::check(
            "1000 x 256 streamed music + 8 effects, output thread",
            || {
                for i in 1..=1000 {
                    while produced.load(Ordering::Acquire) < initial + i * BLOCK {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "refill worker stalled"
                        );
                        std::thread::yield_now();
                    }
                    endpoint.depth.update(|n| n - BLOCK);
                    assert_eq!(output.feed(&mut svc).unwrap().written, BLOCK);
                }
            },
        );
        assert_eq!(svc.position(h), Some(target));
        assert_eq!(endpoint.puts.get(), target / BLOCK);
    });
}

#[test]
fn short_trim_still_checks_the_last_page() {
    let mut bytes = ogg(LONG).to_vec();
    *bytes.last_mut().unwrap() ^= 1;
    assert!(AudioClip::from_vorbis(&bytes, Some(1)).is_err());
}

fn seal(page: &mut [u8]) {
    page[22..26].fill(0);
    let mut crc = 0_u32;
    for &byte in page.iter() {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc >> 31 == 0 { 0 } else { 0x04c11db7 };
        }
    }
    page[22..26].copy_from_slice(&crc.to_le_bytes());
}

fn rejects_granule(data: &[u8]) {
    let accepted = [None, Some(1)].map(|trim| VorbisSegment::new(data.into(), trim).is_ok());
    assert_eq!(accepted, [false; 2], "pre-scan: full, trim=1");
    for trim in [None, Some(1)] {
        let result = AudioClip::from_vorbis(data, trim);
        assert_eq!(
            result.err().map(|e| e.to_string()).as_deref(),
            Some("granule disagrees with Ogg lacing"),
            "trim={trim:?}"
        );
    }
}

#[test]
fn completed_page_requires_a_granule_even_beyond_trim() {
    let mut data = ogg(LONG).to_vec();
    let page = &mut data[12769..16986];
    assert_eq!(&page[..6], b"OggS\0\0");
    page[6..14].fill(255);
    seal(page);
    rejects_granule(&data);
}

#[test]
fn continuation_without_completion_requires_granule_sentinel() {
    // Split the setup packet across three pages without changing its bytes.
    let original = ogg(MONO);
    let mut data = original[..58].to_vec();
    let page = &original[58..];
    let end = 27 + usize::from(page[26]);
    let mut body = &page[end..];
    let mut middle = 0..0;
    for (i, laces) in [&page[27..29], &page[29..30], &page[30..end]]
        .into_iter()
        .enumerate()
    {
        let start = data.len();
        data.extend(&page[..27]);
        data[start + 5] = u8::from(i != 0);
        data[start + 18] = 1 + i as u8;
        data[start + 26] = laces.len() as u8;
        data.extend(laces);
        let len = laces.iter().map(|&v| usize::from(v)).sum::<usize>();
        data.extend(&body[..len]);
        body = &body[len..];
        if i == 1 {
            assert_eq!(laces, [255]);
            middle = start..data.len();
            data[start + 6..start + 14].fill(255);
        }
        seal(&mut data[start..]);
    }
    let start = data.len();
    data.extend(body);
    data[start + 18] = 4;
    seal(&mut data[start..]);
    let decode = |bytes| AudioClip::from_vorbis(bytes, None).unwrap();
    assert_eq!(decode(&data).frames(), decode(&original).frames());
    let invalid = &mut data[middle];
    invalid[6..14].fill(0);
    seal(invalid);
    rejects_granule(&data);
}

#[test]
fn compressed_clip_limit_precedes_parsing() {
    let bytes = vec![0; (64 << 20) + 1];
    let error = AudioClip::from_vorbis(&bytes, Some(1)).err().unwrap();
    assert_eq!(error.to_string(), "compressed Vorbis exceeds 64 MiB");
}

#[test]
fn dropped_decoder_retires_after_tail_without_idle_wakes() {
    for tail in [0, 13, BLOCK, BLOCK + 5] {
        let (mut worker, stream) = MusicDecoder::new(vec![segment(MONO)], 2 * BLOCK).unwrap();
        let mut service = AudioService::<1>::default();
        let h = service.play_music(stream).unwrap();
        let endpoint = Endpoint::default();
        let mut output = BufferedOutput::new(&endpoint, SupplyPolicy::default());
        assert!(output.feed(&mut service).unwrap().wake_after.is_some());
        assert_eq!(service.position(h), Some(0));
        worker.refill(tail).unwrap();
        drop(worker);
        assert_eq!(output.feed(&mut service).unwrap().written, tail);
        assert_eq!(service.active_voices(), 0);
        assert!(output.feed(&mut service).unwrap().wake_after.is_none());
    }
}
