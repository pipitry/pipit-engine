use super::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

thread_local! { static ALLOCATIONS: Cell<usize> = const { Cell::new(0) }; }

struct Probe;
#[global_allocator]
static PROBE: Probe = Probe;

// SAFETY: forward the exact pointer and layout to System. The default
// realloc and alloc_zeroed implementations also pass through alloc.
unsafe impl GlobalAlloc for Probe {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get().wrapping_add(1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn measure(f: impl FnOnce() -> Result<(), Error>) -> Result<usize, Error> {
    ALLOCATIONS.set(0);
    f()?;
    Ok(ALLOCATIONS.get())
}

fn positive_control() -> Result<usize, Error> {
    let control = measure(|| {
        black_box(Box::new(black_box(19u64)));
        Ok(())
    })?;
    assert!(control > 0);
    Ok(control)
}

const N: usize = 256;

pub fn run(s: &mut Session<'_, '_, '_>, id: TextureId) -> Result<(), Error> {
    let v = view(1, CameraKey::WINDOW, CLEAR);
    let mut sprites = [Sprite2d::default(); N];
    let mut batcher = Scene2dBatcher::with_capacity(N);
    let mut step = |s: &mut Session<'_, '_, '_>, moving: bool, n: usize| {
        if moving {
            for (i, sprite) in sprites.iter_mut().enumerate() {
                sprite.instance.position[0] = ((i % 32) as f32) - 15.5;
                sprite.instance.position[1] = ((i / 32) as f32) - 7.5;
                sprite.instance.rotation += 0.01;
            }
        }
        let scene = batcher
            .prepare(&v.camera, black_box(&sprites[..n]))
            .expect("prepare");
        let r = s
            .submit(
                &[
                    Begin(v),
                    Quads {
                        scene: &scene,
                        textures: &[ImageSource::Texture(id)],
                    },
                    Resolve,
                ],
                None,
            )
            .expect("frame");
        assert_eq!(
            (
                r.drawn_objects,
                r.largest_batch,
                r.uploaded_instances,
                r.uploaded_textures
            ),
            (n as u64, n as u32, usize::from(moving), 0)
        );
        assert!(r.submitted && r.view_submitted && !r.presented && !r.gpu_completed());
    };
    for _ in 0..6 {
        step(s, true, N);
    }
    let control = positive_control()?;
    for moving in [true, false] {
        let before = s.stats();
        let count = measure(|| {
            for _ in 0..300 {
                step(s, moving, N);
            }
            Ok(())
        })?;
        let stats = s.stats();
        let uploads = stats.uploads - before.uploads;
        println!(
            "256 x 300 moving={moving} Rust allocations={count} control={control} device uploads={uploads}"
        );
        assert_eq!(count, 0);
        assert_eq!(uploads, if moving { 300 } else { 0 });
        assert_eq!(
            (
                stats.download_maps,
                stats.downloads,
                stats.submitted - before.submitted
            ),
            (before.download_maps, before.downloads, 300)
        );
    }
    let count = measure(|| {
        for _ in 0..150 {
            step(s, true, N - 1);
            step(s, true, N);
        }
        Ok(())
    })?;
    println!("256 -> 255 -> 256 x 150 Rust allocations={count}");
    assert_eq!(count, 0);
    Ok(())
}

/// Reuse the exact material, buffers and camera from the interleaved pixel
/// check. Only setup and high-water warmup are outside the measured loop.
pub(super) fn interleaved(
    s: &mut Session<'_, '_, '_>,
    view: View,
    textures: &[ImageSource],
    mesh: FrameCommand<'_>,
) -> Result<(), Error> {
    let mut first = Scene2dBatcher::with_capacity(N);
    let mut last = Scene2dBatcher::with_capacity(N);
    let mut sprites = [Sprite2d::default(); N];
    let mut step = |s: &mut Session<'_, '_, '_>, a: usize, b: usize| {
        sprites[0].instance.rotation += 0.01;
        let under = first
            .prepare(&view.camera, black_box(&sprites[..a]))
            .map_err(|_| Error::InvalidLimits)?;
        let over = last
            .prepare(&view.camera, black_box(&sprites[N - b..]))
            .map_err(|_| Error::InvalidLimits)?;
        let r = s.submit(
            &[
                Begin(view),
                Quads {
                    scene: &under,
                    textures,
                },
                mesh,
                Quads {
                    scene: &over,
                    textures,
                },
                Resolve,
            ],
            None,
        )?;
        assert!(r.submitted && r.view_submitted && r.drew_shader(0) && r.drew_shader(1));
        assert_eq!(
            (r.drawn_objects, r.largest_batch),
            ((a + b + 1) as u64, a.max(b) as u32)
        );
        assert_eq!(
            (
                r.uploaded_instances,
                r.uploaded_buffers,
                r.uploaded_textures
            ),
            (1, 0, 0)
        );
        Ok(())
    };
    for _ in 0..6 {
        step(s, N, N)?;
    }
    let control = positive_control()?;
    let before = s.stats();
    let count = measure(|| {
        for _ in 0..100 {
            step(s, N, N / 2)?;
            step(s, N / 4, N - 1)?;
            step(s, N, N)?;
        }
        Ok(())
    })?;
    let after = s.stats();
    println!("Quads -> Mesh -> Quads x 300 Rust allocations={count} control={control}");
    assert_eq!(count, 0);
    assert_eq!(
        (
            after.submitted - before.submitted,
            after.uploads - before.uploads
        ),
        (300, 300)
    );
    assert_eq!(
        (after.downloads, after.download_maps),
        (before.downloads, before.download_maps)
    );
    Ok(())
}
