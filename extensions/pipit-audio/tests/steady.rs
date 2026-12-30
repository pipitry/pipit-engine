use pipit_audio::supply::{BufferedOutput, SupplyPolicy};
use pipit_audio::{BLOCK, Error, Frame, LOW, Pump, Queue, RATE, State, service::*};
use std::{
    cell::{Cell, RefCell},
    hint::black_box,
    sync::Arc,
};

mod allocations {
    pipit_sdl::allocation_probe!();
}

#[cfg(feature = "vorbis")]
#[path = "steady/vorbis.rs"]
mod vorbis;

#[derive(Default)]
struct Endpoint {
    track_depth: bool,
    depth: Cell<usize>,
    fault: Cell<bool>,
    fail_resume: Cell<bool>,
    puts: Cell<usize>,
    full_at: Cell<Option<usize>>,
    buffered: Option<RefCell<Vec<Frame>>>,
}
impl Queue for &Endpoint {
    fn queued(&self) -> Result<usize, Error> {
        Ok(self.depth.get())
    }
    fn put(&mut self, frames: &[Frame]) -> Result<(), Error> {
        if self.fault.get() {
            return Err(Error::RecoveryRequired);
        }
        if self.full_at.get() == Some(self.depth.get()) {
            return Err(Error::Full);
        }
        assert!(black_box(frames).iter().any(|&f| f != [0.; 2]));
        if let Some(buffered) = &self.buffered {
            buffered.borrow_mut().extend_from_slice(frames);
        }
        self.puts.update(|n| n + 1);
        if self.track_depth {
            self.depth.update(|n| n + frames.len());
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn pause(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn resume(&mut self) -> Result<(), Error> {
        if self.fail_resume.get() {
            return Err(Error::RecoveryRequired);
        }
        Ok(())
    }
    fn clear(&mut self) -> Result<(), Error> {
        if let Some(buffered) = &self.buffered {
            buffered.borrow_mut().clear();
        }
        self.depth.set(0);
        Ok(())
    }
}

#[test]
fn buffered_full_keeps_the_committed_prefix_and_retries_without_gaps() {
    let endpoint = Endpoint {
        track_depth: true,
        buffered: Some(RefCell::new(Vec::with_capacity(12 * BLOCK))),
        ..Default::default()
    };
    let buffered = endpoint.buffered.as_ref().unwrap();
    let pcm: Arc<[Frame]> = (0..16 * BLOCK)
        .map(|i| {
            let x = i as f32 / 4096.;
            [x, -x]
        })
        .collect();
    let mut bank = ClipBank::default();
    let id = bank
        .insert(AudioClip::new(pcm.clone(), RATE, None).unwrap())
        .unwrap();
    let mut service = AudioService::<1>::default();
    let h = service.play(&bank, id, BusId::Music).unwrap();
    let mut output = BufferedOutput::new(&endpoint, SupplyPolicy::default());
    assert_eq!(output.feed(&mut service).unwrap().written, 3072);
    let mut heard: Vec<_> = buffered.borrow_mut().drain(..512).collect();
    endpoint.depth.set(2560);
    endpoint.full_at.set(Some(2816));
    let report = output.feed(&mut service).unwrap();
    assert!(report.backpressure && report.wake_after.is_some());
    assert_eq!(report.written, 256);
    assert_eq!(output.state(), State::Stream);
    assert_eq!(output.queued_frames(), Ok(2816));
    assert_eq!(service.position(h), Some(3328));
    assert_eq!(&**buffered.borrow(), &pcm[512..3328]);
    allocations::check("refused block retry", || {
        let refused = output.feed(&mut service).unwrap();
        assert!(refused.backpressure);
        assert_eq!(refused.written, 0);
        assert_eq!(service.position(h), Some(3328));
    });
    endpoint.full_at.set(None);
    let retry = output.feed(&mut service).unwrap();
    assert_eq!(retry.written, 256);
    assert!(!retry.backpressure);
    heard.append(&mut buffered.borrow_mut());
    endpoint.depth.set(0);
    assert_eq!(output.feed(&mut service).unwrap().written, 512);
    heard.extend_from_slice(&buffered.borrow());
    assert_eq!(heard, &*pcm);

    let next = service.play(&bank, id, BusId::Music).unwrap();
    endpoint.fault.set(true);
    assert!(matches!(
        output.feed(&mut service),
        Err(Error::RecoveryRequired)
    ));
    assert_eq!(output.state(), State::Discard);
    assert_eq!(output.queued_frames(), Ok(512));
    assert_eq!(service.position(next), Some(0));
    endpoint.fault.set(false);
    assert_eq!(output.feed(&mut service).unwrap().written, 3072);
    assert_eq!(&**buffered.borrow(), &pcm[..3072]);
}

#[test]
fn buffered_queue_survives_60hz_and_idle_frame_deadlines() {
    assert!(SupplyPolicy::new(2 * BLOCK, BLOCK).is_err());
    assert!(SupplyPolicy::new(4 * BLOCK, 4 * BLOCK).is_err());
    let endpoint = Endpoint {
        track_depth: true,
        ..Default::default()
    };
    let policy = SupplyPolicy::new(12 * BLOCK, 2 * BLOCK).unwrap();
    let mut output = BufferedOutput::new(&endpoint, policy);
    let mut bank = ClipBank::default();
    let id = add(&mut bank, 0.25);
    let mut service = AudioService::<1>::default();
    let h = service.play_looped(&bank, id, BusId::Music).unwrap();
    endpoint.fail_resume.set(true);
    assert!(output.feed(&mut service).is_err());
    assert_eq!(service.position(h), Some(0));
    assert_eq!(output.state(), State::Discard);
    endpoint.fail_resume.set(false);
    assert_eq!(output.feed(&mut service).unwrap().written, 12 * BLOCK);
    for visual in [800, 48000] {
        for _ in 0..60 {
            let supply = output.feed(&mut service).unwrap();
            let queued = endpoint.depth.get();
            let deadline =
                (supply.wake_after.unwrap().as_secs_f64() * f64::from(RATE)).floor() as usize;
            assert!((800..queued).contains(&deadline));
            assert!((11 * BLOCK + 1..=12 * BLOCK).contains(&queued));
            endpoint.depth.set(queued - visual.min(deadline));
        }
    }
    service.stop_all();
    assert!(output.feed(&mut service).unwrap().wake_after.is_some());
    assert_eq!(output.state(), State::Drain);
    endpoint.depth.set(0);
    assert!(output.feed(&mut service).unwrap().wake_after.is_none());
    assert_eq!(output.state(), State::Idle);
}

#[test]
fn default_deadline_covers_bursts_larger_than_the_legacy_pump() {
    let endpoint = Endpoint {
        track_depth: true,
        ..Default::default()
    };
    let mut output = BufferedOutput::new(&endpoint, SupplyPolicy::default());
    let mut bank = ClipBank::default();
    let id = add(&mut bank, 0.25);
    let mut service = AudioService::<1>::default();
    service.play_looped(&bank, id, BusId::Music).unwrap();
    const PERIOD: usize = 1024;
    let mut phase = PERIOD - 1;
    for _ in 0..400 {
        let report = output.feed(&mut service).unwrap();
        let until = (report.wake_after.unwrap().as_secs_f64() * f64::from(RATE)).ceil() as usize;
        let queued = output.queued_frames().unwrap();
        assert_eq!(queued, 3072);
        phase += until + 480; // up to 10ms late on every wake
        let drained = phase / PERIOD * PERIOD;
        phase %= PERIOD;
        assert!(drained < queued);
        endpoint.depth.set(queued - drained);
    }
}

fn add(bank: &mut ClipBank, value: f32) -> ClipId {
    let clip = AudioClip::new(Arc::from([[value, -value]; 7]), RATE, None).unwrap();
    bank.insert(clip).unwrap()
}

#[test]
fn steady_play_mix_and_pump() {
    let mut bank = ClipBank::default();
    let looping = add(&mut bank, 0.125);
    let transient = add(&mut bank, 0.25);
    let endpoint = Endpoint::default();
    let mut pump = Pump::new(&endpoint);
    let mut service = AudioService::<2>::default();
    service.play_looped(&bank, looping, BusId::Music).unwrap();
    let mut tick = |i: usize| {
        let gain = if i.is_multiple_of(2) { 0.5 } else { 0.75 };
        service.set_bus_gain(BusId::Music, black_box(gain)).unwrap();
        service.play(&bank, transient, BusId::Sfx).unwrap();
        assert_eq!(service.pump(&mut pump), Ok(BLOCK));
        assert_eq!(service.active_voices(), 1);
    };
    tick(0);
    allocations::check("1000 blocks x 256 frames, loop + one-shot + bus", || {
        for i in 0..1000 {
            tick(i);
        }
    });
    assert_eq!(endpoint.puts.get(), 1001);
}

#[test]
fn silence_backpressure_and_failed_writes() {
    let mut bank = ClipBank::default();
    let id = add(&mut bank, 0.5);
    let inverse = add(&mut bank, -0.5);
    let endpoint = Endpoint::default();
    let mut output = Pump::new(&endpoint);
    let mut svc = AudioService::<2>::default();
    let h = svc.play_looped(&bank, id, BusId::Voice).unwrap();
    let opposite = svc.play_looped(&bank, inverse, BusId::Voice).unwrap();
    assert_eq!(svc.pump(&mut output), Ok(0));
    assert_eq!(endpoint.puts.get(), 0);
    assert_eq!(svc.position(h), Some(BLOCK % 7));
    svc.stop(opposite).unwrap();
    endpoint.fault.set(true);
    assert!(svc.pump(&mut output).is_err());
    assert_eq!(svc.position(h), Some(BLOCK % 7));
    assert_eq!(output.state(), State::Discard);
    endpoint.fault.set(false);
    assert_eq!(svc.pump(&mut output), Ok(BLOCK));
    endpoint.depth.set(LOW + 1);
    assert_eq!(svc.pump(&mut output), Ok(0));
    assert_eq!(svc.position(h), Some((2 * BLOCK) % 7));
    endpoint.depth.set(0);
    svc.set_bus_muted(BusId::Master, true);
    svc.pump(&mut output).unwrap();
    assert_eq!(output.state(), State::Drain);
    svc.stop_all();
    for _ in 0..3 {
        assert_eq!(svc.pump(&mut output), Ok(0));
    }
    assert_eq!(output.state(), State::Idle);
    assert_eq!(endpoint.puts.get(), 1);
}

#[test]
fn lost_output_releases_started_and_unsubmitted_voices_together() {
    let mut bank = ClipBank::default();
    let id = add(&mut bank, 0.25);
    let endpoint = Endpoint::default();
    let mut pump = Pump::new(&endpoint);
    let mut service = AudioService::<2>::default();
    let started = service.play_looped(&bank, id, BusId::Music).unwrap();
    assert_eq!(service.pump_or_retire(Some(&mut pump)), Ok(BLOCK));
    let waiting = service.play(&bank, id, BusId::Sfx).unwrap();
    endpoint.fault.set(true);
    assert!(matches!(
        service.pump_or_retire(Some(&mut pump)),
        Err(Error::RecoveryRequired)
    ));
    assert_eq!(service.position(started), Some(BLOCK % 7));
    assert_eq!(service.position(waiting), Some(0));
    assert_eq!(service.pump_or_retire::<&Endpoint>(None), Ok(0));
    assert_eq!(service.active_voices(), 0);
    assert_eq!(endpoint.puts.get(), 1);
    for old in [started, waiting] {
        service.play(&bank, id, BusId::Sfx).unwrap();
        assert_eq!(service.position(old), None);
    }
}

#[test]
fn distinct_start_frames_and_gains_mix_exactly_and_retire_both_handles() {
    use pipit_audio::{Mixer, PlaybackSettings, Volume};
    let mut mixer = Mixer::<2>::default();
    let pcm = [0.125, 0.25, 0.5, 1.].map(|v| [v, -v]);
    let first = PlaybackSettings::default().play(&mut mixer, &pcm).unwrap();
    let tail = PlaybackSettings {
        start_position: Some(std::time::Duration::from_micros(42)), // frame 2 at 48 kHz
        volume: Volume::Linear(0.5),
        paused: false,
    }
    .play(&mut mixer, &pcm)
    .unwrap();
    assert_eq!(mixer.position(tail), Some(2));
    let mut block = [[0.; 2]; BLOCK];
    assert_eq!(mixer.mix(&mut block), 4);
    assert_eq!(block[..4], [0.375, 0.75, 0.5, 1.].map(|v| [v, -v]));
    assert_eq!(mixer.live(), 0);
    assert_eq!([first, tail].map(|id| mixer.position(id)), [None; 2]);
}
