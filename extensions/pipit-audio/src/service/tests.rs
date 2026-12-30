use super::*;
use crate::RATE;
use std::sync::Arc;

fn samples() -> Arc<[Frame]> {
    Arc::from([[0.25, -0.25], [0.5, -0.5], [0.75, -0.75], [1., -1.]])
}
fn region(start_frame: usize, end_frame: usize) -> LoopRegion {
    LoopRegion {
        start_frame,
        end_frame,
    }
}
fn load(bank: &mut ClipBank) -> ClipId {
    let clip = AudioClip::new(samples(), RATE, Some(region(1, 3))).unwrap();
    bank.insert(clip).unwrap()
}

#[test]
fn invalid_clip_data_never_reaches_the_mixer() {
    assert_eq!(
        AudioClip::new(samples(), 44100, None).unwrap_err(),
        ServiceError::InvalidRate
    );
    for bad in [Arc::from([]), Arc::from([[f32::NAN, 0.]])] {
        assert_eq!(
            AudioClip::new(bad, RATE, None).unwrap_err(),
            ServiceError::InvalidPcm
        );
    }
    for bounds in [region(1, 1), region(3, 1), region(3, 5)] {
        assert_eq!(
            AudioClip::new(samples(), RATE, Some(bounds)).unwrap_err(),
            ServiceError::InvalidLoop
        );
    }
}

#[test]
fn foreign_and_reused_clip_and_playback_handles_are_rejected() {
    let mut bank = ClipBank::default();
    let mut other = ClipBank::default();
    let (a, b) = (load(&mut bank), load(&mut other));
    let mut first = AudioService::<1>::default();
    let mut second = AudioService::<1>::default();
    assert!(bank.remove(b).is_none());
    assert_eq!(
        first.play(&other, a, BusId::Music),
        Err(ServiceError::InvalidClip)
    );
    let voice = first.play(&bank, a, BusId::Music).unwrap();
    let foreign = second.play(&other, b, BusId::Music).unwrap();
    assert_eq!(
        first.play(&bank, a, BusId::Voice),
        Err(ServiceError::NoFreeVoice)
    );
    assert_eq!(first.stop(foreign), Err(ServiceError::InvalidPlayback));
    bank.remove(a).unwrap();
    let new = load(&mut bank);
    assert!(bank.get(a).is_none());
    assert!(first.is_playing(voice));
    let mut out = [[1.; 2]; BLOCK];
    assert_eq!(first.mix(&mut out), 4);
    assert_eq!(&out[..4], &*samples());
    assert_eq!(out[4], [0.; 2]);
    let current = first.play(&bank, new, BusId::Sfx).unwrap();
    assert!(first.seek(voice, 0).is_err() && first.stop(voice).is_err());
    first.stop(current).unwrap();
    assert_eq!(first.active_voices(), 0);
}

#[test]
fn intro_repeat_and_seek_keep_the_half_open_end() {
    let mut bank = ClipBank::default();
    let id = load(&mut bank);
    let mut service = AudioService::<1>::default();
    let h = service.play_looped(&bank, id, BusId::Voice).unwrap();
    let mut out = [[0.; 2]; BLOCK];
    let pcm = samples();
    for block in 0..3 {
        assert_eq!(service.mix(&mut out), BLOCK);
        for (i, &frame) in out.iter().enumerate() {
            let n = block * BLOCK + i;
            assert_eq!(frame, pcm[if n == 0 { 0 } else { 1 + (n - 1) % 2 }]);
        }
    }
    service.seek(h, 1).unwrap();
    assert!(service.seek(h, 3).is_err());
    service.pause(h).unwrap();
    assert!(!service.is_playing(h));
    assert_eq!(service.mix(&mut out), 0);
    assert_eq!(service.position(h), Some(1));
    service.resume(h).unwrap();
    service.mix(&mut out);
    assert_eq!(out[0], pcm[1]);
    service.stop_all();
    assert_eq!(service.position(h), None);
}

#[test]
fn bus_gain_hierarchy_and_mute_preserve_state() {
    let mut bank = ClipBank::default();
    let id = load(&mut bank);
    let mut svc = AudioService::<2>::default();
    let h = svc.play_looped(&bank, id, BusId::Music).unwrap();
    let mut out = [[0.; 2]; BLOCK];
    svc.set_gain(h, 0.5).unwrap();
    svc.set_bus_gain(BusId::Music, 0.5).unwrap();
    svc.set_bus_gain(BusId::Master, 0.5).unwrap();
    for gain in [f32::NAN, f32::INFINITY, -0.5] {
        assert!(svc.set_bus_gain(BusId::Music, gain).is_err());
        assert!(svc.set_gain(h, gain).is_err());
    }
    for bus in [BusId::Master, BusId::Music] {
        svc.set_bus_muted(bus, true);
        assert_eq!(svc.mix(&mut out), 0);
        assert_eq!(svc.position(h), Some(0));
        svc.set_bus_muted(bus, false);
    }
    svc.play(&bank, id, BusId::Master).unwrap();
    svc.mix(&mut out);
    assert_eq!(out[0], [0.15625, -0.15625]);
    assert_eq!(svc.active_voices(), 1);
    svc.set_gain(h, f32::MAX).unwrap();
    svc.mix(&mut out);
    assert_eq!(out[0], [1., -1.]);
}

#[test]
fn independent_routes_share_only_the_master_budget() {
    use BusId::*;
    let mut bank = ClipBank::default();
    let id = load(&mut bank);
    let mut svc = AudioService::<5>::default();
    svc.set_bus_limit(Effects, 1);
    svc.set_bus_limit(Ui, 2);
    svc.set_bus_limit(Master, 4);
    let fx = svc.play_looped(&bank, id, Sfx).unwrap();
    svc.play_looped(&bank, id, Ui).unwrap();
    let ui = svc.play_looped(&bank, id, Ui).unwrap();
    svc.pause(ui).unwrap();
    for bus in [Ui, Effects, Sfx] {
        assert_eq!(svc.play(&bank, id, bus), Err(ServiceError::NoFreeVoice));
    }
    let music = svc.play_looped(&bank, id, Music).unwrap();
    assert_eq!(svc.play(&bank, id, Voice), Err(ServiceError::NoFreeVoice));
    svc.set_bus_gain(Master, 0.5).unwrap();
    svc.set_bus_gain(Effects, 0.25).unwrap();
    svc.set_bus_gain(Ui, 0.5).unwrap();
    svc.set_bus_gain(Music, 0.125).unwrap();
    let mut out = [[0.; 2]; BLOCK];
    svc.mix(&mut out);
    assert_eq!(out[0][0], 0.25 * 0.5 * (0.25 + 0.5 + 0.125));
    svc.set_bus_muted(Sfx, true);
    svc.set_focused(false);
    assert_eq!(svc.mix(&mut out), 0);
    assert!(!svc.is_playing(music));
    svc.set_focused(true);
    assert!(svc.is_playing(music));
    assert!(!svc.is_playing(fx) && !svc.is_playing(ui));
    svc.mix(&mut out);
    assert_eq!(out[0][0], 0.75 * 0.5 * (0.5 + 0.125));
    svc.stop(ui).unwrap();
    svc.play(&bank, id, Ui).unwrap();
    assert_eq!(svc.resume(ui), Err(ServiceError::InvalidPlayback));
}

#[test]
fn fades_and_duck_follow_only_committed_sample_time() {
    let mut bank = ClipBank::default();
    let clip = AudioClip::new(vec![[0.5; 2]; 24000].into(), RATE, None).unwrap();
    let id = bank.insert(clip).unwrap();
    let mut svc = AudioService::<1>::default();
    let bus = BusId::Music;
    let voice = svc.play_looped(&bank, id, bus).unwrap();
    svc.set_bus_gain(bus, 0.).unwrap();
    svc.fade_bus(bus, 0.8, 12000).unwrap();
    svc.duck_bus(bus, 0.5, 512).unwrap();
    assert!(svc.duck_bus(bus, 1.5, 0).is_err());
    let mut block = [[0.; 2]; BLOCK];
    svc.preview(&mut block);
    svc.set_focused(false);
    assert_eq!(svc.mix(&mut block), 0);
    svc.set_focused(true);
    for b in 0..48 {
        svc.mix(&mut block);
        for (i, frame) in block.iter().enumerate() {
            let n = (b * BLOCK + i) as f32;
            let expected = 0.4 * (n / 12000.).min(1.) * (1. - 0.5 * (n / 512.).min(1.));
            assert!((frame[0] - expected).abs() < 1e-6);
        }
    }
    svc.duck_bus(bus, 1., 0).unwrap();
    svc.fade_bus(bus, 0., 103).unwrap();
    assert_eq!(svc.mix(&mut block), 103);
    assert_eq!(block[0], [0.4; 2]);
    assert_eq!(block[103], [0.; 2]);
    assert_eq!(svc.mix(&mut block), 0);
    assert_eq!(svc.position(voice), Some(48 * BLOCK + 103));
}
