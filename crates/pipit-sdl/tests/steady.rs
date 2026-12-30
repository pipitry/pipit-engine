//! Count Rust allocations on the producer thread, not inside a native driver.
use pipit_sdl::Error;
use pipit_sdl::audio::{BLOCK, Frame, Mixer, Pump, Queue, Volume};
#[path = "support/allocations.rs"]
mod allocations;
use std::hint::black_box;

struct Sink;
impl Queue for Sink {
    fn queued(&self) -> Result<usize, Error> {
        Ok(0)
    }
    fn put(&mut self, frames: &[Frame]) -> Result<(), Error> {
        black_box(frames);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn pause(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn resume(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn clear(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

#[test]
fn steady_producer_has_no_heap_traffic() {
    let clip = black_box([[0.125, -0.25]; BLOCK]);
    let mut pump = Pump::new(Sink);
    let mut mixer = Mixer::<4>::default();
    let mut round = || {
        for _ in 0..4 {
            mixer.play(&clip, 0, Volume::UNITY, false).unwrap();
        }
        assert_eq!(pump.tick(&mut mixer), Ok(BLOCK));
        assert_eq!(mixer.live(), 0);
    };
    round();
    allocations::check("4096 x 256 frames, 4 voices", || {
        for _ in 0..4096 {
            round();
        }
    });
}
