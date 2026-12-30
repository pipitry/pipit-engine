//! Main-thread smoke test. Set SDL_AUDIO_DRIVER=dummy; never feed a speaker.
#[path = "../tests/support/allocations.rs"]
mod allocations;
use pipit_sdl::audio::{BLOCK, HIGH, Mixer, Pump, State, Volume};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn SDL_GetVersion() -> i32;
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut pump = Pump::open()?;
    // SAFETY: SDL_GetVersion takes no arguments and returns a packed integer.
    println!(
        "SDL={} audio={}",
        unsafe { SDL_GetVersion() },
        pump.driver()?
    );
    assert_eq!(pump.driver()?, "dummy", "run with SDL_AUDIO_DRIVER=dummy");
    assert!(pump.paused());
    let mut mixer = Mixer::<1>::default();
    let clip = [[f32::EPSILON, 0.]; BLOCK + 7];
    for round in 0..2 {
        assert_eq!(pump.state(), State::Discard);
        mixer.play(&clip, 0, Volume::UNITY, false).unwrap();
        assert_eq!(pump.tick(&mut mixer)?, BLOCK);
        assert!(!pump.paused());
        assert_eq!(pump.state(), State::Stream);
        assert_eq!(pump.tick(&mut mixer)?, 7);
        assert_eq!(pump.tick(&mut mixer)?, 0);
        assert_eq!(pump.state(), State::Drain);
        let depth = pump.queued_frames()?;
        assert!(depth <= HIGH);
        let deadline = Instant::now() + Duration::from_secs(2);
        while pump.state() != State::Idle {
            assert!(Instant::now() < deadline, "device failed to drain");
            std::thread::sleep(Duration::from_millis(2));
            assert_eq!(pump.tick(&mut mixer)?, 0);
        }
        assert!(pump.paused());
        assert_eq!(pump.queued_frames()?, 0);
        println!(
            "round={round} submitted={} drain_sample={depth} idle=0 paused",
            clip.len()
        );
        mixer.play(&clip, 0, Volume::UNITY, false).unwrap();
        assert_eq!(pump.tick(&mut mixer)?, BLOCK);
        pump.discard()?;
        assert!(pump.paused());
        assert_eq!(pump.queued_frames()?, 0);
        assert_eq!(pump.tick(&mut mixer)?, 7);
        if round == 0 {
            pump.reopen()?;
        }
    }
    let block = [[0., f32::EPSILON]; BLOCK];
    let deadline = Instant::now() + Duration::from_secs(5);
    allocations::check("SDL dummy 128 x 256 frames, 1 voice", || {
        for _ in 0..128 {
            mixer.play(&block, 0, Volume::UNITY, false).unwrap();
            while pump.tick(&mut mixer).unwrap() == 0 {
                assert!(Instant::now() < deadline, "device failed to consume");
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(mixer.live(), 0);
        }
    });
    Ok(())
}
