//! Allow asynchronous window managers to deliver the real resize, without
//! injecting events or assuming that logical units and pixels are identical.
use pipit_sdl::{
    Error,
    window::{Event, Metrics},
};
use std::time::{Duration, Instant};

pub fn observe(
    before: Metrics,
    requested: [i32; 2],
    mut sample: impl FnMut() -> Result<(Option<Event>, Metrics), Error>,
) -> Result<Metrics, Error> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut resized = false;
    let mut pixels = None;
    loop {
        let (event, actual) = sample()?;
        match event {
            Some(Event::Resized(size)) => resized = size == requested,
            Some(Event::PixelSize(size)) => pixels = Some(size),
            _ => {}
        }
        if resized
            && actual.logical == requested
            && actual.pixels != before.pixels
            && pixels == Some(actual.pixels)
        {
            assert!(actual.pixels.iter().all(|&n| n > 0));
            println!("hidden Resized + PixelSize matched: {actual:?}");
            return Ok(actual);
        }
        assert!(
            Instant::now() < deadline,
            "resize to {requested:?}: {actual:?}, resized={resized}, pixels={pixels:?}"
        );
        if event.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn old_pixels_before_logical_resize_do_not_end_observation() {
    let before = Metrics {
        logical: [20, 20],
        pixels: [40, 40],
        scale: 2.,
    };
    let pending = Metrics {
        logical: [30, 30],
        ..before
    };
    let after = Metrics {
        pixels: [60, 60],
        ..pending
    };
    let mut samples = [
        (Event::PixelSize(before.pixels), before),
        (Event::Resized(after.logical), pending),
        (Event::PixelSize(after.pixels), after),
    ]
    .into_iter();
    let observed = observe(before, after.logical, || {
        let (event, actual) = samples.next().unwrap();
        Ok((Some(event), actual))
    })
    .unwrap();
    assert_eq!(observed, after);
}
