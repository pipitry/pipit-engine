//! Run with a trusted package built from the offline copyValues fixture.
#[cfg(feature = "full")]
#[path = "support/coexist.rs"]
mod coexist;

use pipit_pshd::{Binding, Kind, Layout, Stage};
use pipit_sdl::{Error, Kernel, Offscreen, Receipt};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("expected a copyValues .pshd path")?;
    let package = std::fs::read(path)?;
    let storage = |kind| Binding {
        kind,
        slot: 0,
        bytes: 16,
    };
    let expected = Layout::new(
        Stage::Compute,
        [8, 1, 1],
        vec![storage(Kind::ReadBuffer), storage(Kind::WriteBuffer)],
    )?;
    let kernel = Kernel::parse(&package, "copyValues", &expected)?;
    let mut gpu = Offscreen::new(&kernel, 2, 16)?;
    #[cfg(feature = "full")]
    let window = coexist::with_gpu()?;
    println!("driver={} payload={:?}", gpu.driver(), gpu.format());
    assert_eq!(gpu.submit(&[])?, Receipt::Idle);
    assert_eq!(gpu.submit(&[[1.; 4]; 7]), Err(Error::InvalidDispatch));
    assert_eq!(gpu.stats().allocated_sets, 0);
    assert_eq!(gpu.try_read()?, None);
    let mut compared = 0;
    for round in 0..3 {
        let frames = [8, 16].map(|len| {
            (0..len)
                .map(|i| {
                    let n = (1 + i + round * 32 + len) as f32;
                    [n, -n, n * 0.25, n + 0.5]
                })
                .collect::<Vec<_>>()
        });
        for frame in &frames {
            assert_eq!(gpu.submit(frame)?, Receipt::OffscreenSubmitted);
        }
        assert_eq!(gpu.submit(&frames[0]), Err(Error::Full));
        for (index, expected) in frames.into_iter().enumerate() {
            // Exercise both fence APIs even when the GPU completes immediately.
            let actual = if index == 0
                && let Some(data) = gpu.try_read()?
            {
                data
            } else {
                gpu.wait_read()?.ok_or("lost readback")?
            };
            assert_eq!(actual, expected);
            compared += actual.len();
        }
    }
    let stats = gpu.stats();
    assert_eq!((stats.submitted, stats.outstanding), (6, 0));
    assert_eq!((stats.allocated_sets, stats.reused_sets), (2, 4));
    println!("matched {compared} float4s; {stats:?}");
    #[cfg(feature = "full")]
    {
        drop(gpu);
        coexist::after_gpu(window)?;
    }
    Ok(())
}
