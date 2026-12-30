//! Headless pixel conformance on the SDL main thread.
#[path = "../tests/support/allocations.rs"]
mod allocations;
#[cfg(feature = "full")]
#[path = "support/coexist.rs"]
mod coexist;
#[cfg(feature = "full")]
#[path = "support/resize.rs"]
mod resize;

use pipit_pshd::{Binding, Kind, Layout, Shader, Stage};
use pipit_sdl::{Error, Receipt, graphics::*};

const SIZE: [u32; 2] = [8, 6];
const FULL: Rect = Rect::full(SIZE);
const BLUE: LoadOp = LoadOp::Clear([0., 0., 1., 1.]);
const WHITE: [f32; 4] = [1.; 4];

unsafe extern "C" {
    fn SDL_GetVersion() -> i32;
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::path::PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected fixture directory")?,
    );
    let mut bytes = Vec::new();
    for file in ["triangle", "tint", "stream", "read"] {
        bytes.push(std::fs::read(path.join(format!("{file}.pshd")))?);
    }
    let shaders = bytes
        .iter()
        .map(|b| Shader::from_bytes(b))
        .collect::<Result<Vec<_>, _>>()?;
    let slot = |kind, bytes| Binding {
        kind,
        bytes,
        slot: 0,
    };
    let procedural = Layout::new(Stage::Vertex, [0; 3], vec![])?;
    let tint = Layout::new(
        Stage::Fragment,
        [0; 3],
        vec![slot(Kind::Sampler, 0), slot(Kind::Uniform, 16)],
    )?;
    let stream = Layout::new(Stage::Vertex, [0; 3], vec![slot(Kind::ReadBuffer, 16)])?;
    let read = Layout::new(Stage::Fragment, [0; 3], vec![slot(Kind::ReadTexture, 0)])?;
    let mut program = Program {
        vertex: StageSpec {
            shader: &shaders[0],
            entry: "position",
            layout: &procedural,
        },
        fragment: StageSpec {
            shader: &shaders[1],
            entry: "shade",
            layout: &tint,
        },
    };
    let indexed = Program {
        vertex: StageSpec {
            shader: &shaders[2],
            entry: "transform",
            layout: &stream,
        },
        fragment: StageSpec {
            shader: &shaders[3],
            entry: "readInk",
            layout: &read,
        },
    };
    program.fragment.layout = &read;
    assert!(program.select(&[pipit_pshd::Format::Msl]).is_err());
    program.fragment.layout = &tint;
    #[cfg(feature = "full")]
    let mut retained = None;
    GraphicsDevice::with_transfer_limits(&program, 512, 4096, |gpu| {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            assert_eq!(gpu.driver(), "metal");
            assert_eq!(gpu.format(), pipit_pshd::Format::Msl);
        }
        // SAFETY: SDL version query has no pointer arguments.
        println!(
            "SDL={} driver={} payload={:?}",
            unsafe { SDL_GetVersion() },
            gpu.driver(),
            gpu.format()
        );
        let mut target = gpu.texture(SIZE, TextureKind::Color)?;
        let sampler = gpu.sampler(Filter::Nearest)?;
        let pipe = gpu.pipeline(&program, &[], Blend::Opaque)?;
        let mut source = gpu.texture([1, 1], TextureKind::Color)?;
        layers(gpu, &mut target, &mut source, &pipe, &sampler)?;
        atlas(gpu, &mut target, &pipe, &sampler)?;
        blending(gpu, &mut target, &program, &sampler)?;
        // The first stream fits the baseline. The remaining streams and
        // texture share a spill, all consumed by the same indexed draw.
        let spills = gpu.stats().transient_sets;
        streams(gpu, &mut target, &indexed)?;
        assert_eq!(gpu.stats().transient_sets, spills + 1);
        assert_eq!(gpu.stats().released_transient_sets, spills + 1);
        staged_buffers(gpu)?;
        println!("pixel checks: {:?}", gpu.stats());
        steady(gpu, &mut target, &source, &pipe, &sampler)?;
        #[cfg(feature = "full")]
        {
            retained = Some(hidden(gpu, &target)?);
        }
        Ok(())
    })?;
    #[cfg(feature = "full")]
    coexist::after_gpu(retained.unwrap())?;
    Ok(())
}

fn verify<'d>(
    gpu: &mut GraphicsDevice<'d>,
    target: &Texture2D<'d>,
    expected: impl Fn(usize, usize) -> [u8; 4],
) -> Result<(), Error> {
    let mut out = [0; 192];
    gpu.read_pixels(target, &mut out)?;
    for (i, pixel) in out.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i % 8, i / 8);
        assert_eq!(*pixel, expected(x, y), "pixel ({x},{y})");
    }
    Ok(())
}

fn paint<'d>(
    pass: &mut RenderPass<'_, 'd>,
    pipeline: &GraphicsPipeline<'d>,
    src: &Texture2D<'d>,
    sampler: &Sampler<'d>,
    tint: [f32; 4],
) -> Result<(), Error> {
    pass.draw_primitives(
        3,
        1,
        0,
        &Draw {
            pipeline,
            vertices: None,
            vertex: &[],
            fragment: &[Input::Sampled(src, sampler), Input::Uniform(&[tint])],
        },
    )
}

fn layers<'d>(
    gpu: &mut GraphicsDevice<'d>,
    target: &mut Texture2D<'d>,
    source: &mut Texture2D<'d>,
    pipe: &GraphicsPipeline<'d>,
    sampler: &Sampler<'d>,
) -> Result<(), Error> {
    let result = gpu.frame(|frame| {
        frame.pass(source, LoadOp::Clear(WHITE), |_| Ok(()))?;
        assert!(source.blend_ready() && source.sample_ready());
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        for (load, viewport, scissor, tint) in [
            (BLUE, rect(1, 1, 5, 4), rect(2, 2, 3, 2), [1., 0., 0., 1.]),
            (
                LoadOp::Load,
                rect(3, 1, 3, 3),
                rect(4, 0, 4, 5),
                [0., 1., 0., 1.],
            ),
        ] {
            frame.pass(target, load, |p| {
                p.viewport(viewport)?;
                p.scissor(scissor)?;
                paint(p, pipe, source, sampler, tint)
            })?;
        }
        Ok(())
    })?;
    assert_eq!(result, Receipt::OffscreenSubmitted);
    verify(gpu, target, |x, y| {
        if (4..6).contains(&x) && (1..4).contains(&y) {
            [0, 255, 0, 255]
        } else if (2..5).contains(&x) && (2..4).contains(&y) {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        }
    })?;
    println!("Clear + Load: matched 48/48 (38 blue, 4 red, 6 green)");
    Ok(())
}

fn atlas<'d>(
    gpu: &mut GraphicsDevice<'d>,
    target: &mut Texture2D<'d>,
    pipe: &GraphicsPipeline<'d>,
    sampler: &Sampler<'d>,
) -> Result<(), Error> {
    let mut atlas = gpu.texture(SIZE, TextureKind::R8)?;
    let dirty = Rect {
        x: 2,
        y: 1,
        width: 3,
        height: 2,
    };
    let ink = [1, 64, 255, 128, 192, 17];
    let before = gpu.stats();
    let aborted = gpu.frame(|f| {
        f.upload_texture(&mut atlas, FULL, &[255; 48])?;
        f.pass(target, BLUE, |p| {
            assert!(p.scissor(Rect::full([9, 6])).is_err());
            Ok(())
        })
    });
    assert!(aborted.is_err() && !atlas.sample_ready());
    assert_eq!(gpu.stats().submitted, before.submitted);
    assert_eq!(gpu.stats().uploads, before.uploads);
    let _ = gpu.frame(|f| f.upload_texture(&mut atlas, FULL, &[0; 48]))?;
    let _ = gpu.frame(|f| {
        f.upload_texture(&mut atlas, dirty, &ink)?;
        f.pass(target, BLUE, |p| paint(p, pipe, &atlas, sampler, WHITE))
    })?;
    verify(gpu, target, |x, y| {
        let r = if (2..5).contains(&x) && (1..3).contains(&y) {
            ink[(y - 1) * 3 + x - 2]
        } else {
            0
        };
        [r, 0, 0, 255]
    })?;
    println!("R8: matched 48/48, red={ink:?}, 42 unchanged black, cancellation rolled back");
    Ok(())
}

fn blending<'d>(
    gpu: &mut GraphicsDevice<'d>,
    target: &mut Texture2D<'d>,
    program: &Program<'_>,
    sampler: &Sampler<'d>,
) -> Result<(), Error> {
    let mut src = gpu.texture([1, 1], TextureKind::Rgba8)?;
    let mut check = |mode, background, rgba: [u8; 4], expected| {
        let pipeline = gpu.pipeline(program, &[], mode)?;
        let _ = gpu.frame(|f| {
            f.upload_texture(&mut src, Rect::full([1, 1]), &rgba)?;
            f.pass(target, background, |p| {
                paint(p, &pipeline, &src, sampler, WHITE)
            })
        })?;
        verify(gpu, target, |_, _| expected)
    };
    // Equivalent straight and premultiplied inputs must still agree over blue.
    for (mode, red) in [(Blend::Straight, 255), (Blend::Premultiplied, 128)] {
        check(mode, BLUE, [red, 0, 0, 128], [128, 0, 127, 255])?;
    }
    // Same source bytes for every mode; neither alpha nor RGB saturates.
    let background = LoadOp::Clear([150., 120., 90., 153.].map(|v| v / 255.));
    for (mode, expected) in [
        (Blend::Opaque, [51, 34, 17, 85]),
        (Blend::Straight, [117, 91, 66, 187]),
        (Blend::Premultiplied, [151, 114, 77, 187]),
        (Blend::Add, [201, 154, 107, 181]),
        (Blend::Subtract, [99, 86, 73, 125]),
        (Blend::Multiply, [30, 16, 6, 51]),
    ] {
        check(mode, background, [51, 34, 17, 85], expected)?;
        println!("{mode:?}: matched 48/48 {expected:?}");
    }
    Ok(())
}

fn streams<'d>(
    gpu: &mut GraphicsDevice<'d>,
    target: &mut Texture2D<'d>,
    program: &Program<'_>,
) -> Result<(), Error> {
    let pipeline = gpu.pipeline(program, &[Attribute::Float2; 2], Blend::Opaque)?;
    let mut vertices = gpu.buffer(BufferKind::Vertex, 64)?;
    let mut indices = gpu.buffer(BufferKind::Index32, 24)?;
    let mut storage = gpu.buffer(BufferKind::Storage, 32)?;
    let mut ink = gpu.texture([2, 2], TextureKind::Storage)?;
    let quad = [
        -1., 1., 0., 0., 1., 1., 1., 0., 1., -1., 1., 1., -1., -1., 0., 1.,
    ]
    .map(f32::to_ne_bytes);
    let order = [0, 1, 2, 2, 3, 0].map(u32::to_ne_bytes);
    // Each instance maps the full ink texture to its own 4x6 half.
    let transforms = [0.5, 1., -0.5, 0., 0.5, 1., 0.5, 0.].map(f32::to_ne_bytes);
    let colors = [
        [11, 22, 33, 255],
        [44, 55, 66, 255],
        [77, 88, 99, 255],
        [0, 1, 2, 255],
    ];
    let _ = gpu.frame(|f| {
        f.upload_buffer(&mut vertices, 0, quad.as_flattened())?;
        f.upload_buffer(&mut indices, 0, order.as_flattened())?;
        f.upload_buffer(&mut storage, 0, transforms.as_flattened())?;
        f.upload_texture(&mut ink, Rect::full([2, 2]), colors.as_flattened())?;
        f.pass(target, BLUE, |p| {
            p.draw_indexed(
                6,
                2,
                0,
                &indices,
                &Draw {
                    pipeline: &pipeline,
                    vertices: Some(&vertices),
                    vertex: &[Input::ReadBuffer(&storage)],
                    fragment: &[Input::ReadTexture(&ink)],
                },
            )
        })
    })?;
    verify(gpu, target, |x, y| colors[(y / 3) * 2 + (x % 4) / 2])?;
    println!(
        "indexed x2, vertex + storage buffer + storage texture: matched 48/48 (24 left, 24 right)"
    );
    Ok(())
}

fn staged_buffers(gpu: &mut GraphicsDevice<'_>) -> Result<(), Error> {
    let a = gpu.gpu_buffer(BufferKind::Storage, 512)?;
    let b = gpu.gpu_buffer(BufferKind::Storage, 2048)?;
    let c = gpu.gpu_buffer(BufferKind::Storage, 1536)?;
    let before = gpu.stats();
    let _ = gpu.frame(|f| {
        f.write_buffer(a, 0, &[1; 512])?;
        f.write_buffer(b, 0, &[2; 2048])?;
        f.write_buffer(c, 0, &[3; 1536])
    })?;
    let mut data = [0; 2048];
    for (id, value) in [(a, 1), (b, 2), (c, 3)] {
        let dst = &mut data[..id.range().bytes as usize];
        gpu.read_buffer(id.range(), dst)?;
        assert!(dst.iter().all(|&b| b == value));
        gpu.release_buffer(id)?;
    }
    let after = gpu.stats();
    assert_eq!(after.transient_sets - before.transient_sets, 3);
    assert_eq!(after.released_transient_sets, after.transient_sets);
    Ok(())
}

fn steady<'d>(
    gpu: &mut GraphicsDevice<'d>,
    target: &mut Texture2D<'d>,
    src: &Texture2D<'d>,
    pipe: &GraphicsPipeline<'d>,
    sampler: &Sampler<'d>,
) -> Result<(), Error> {
    let before = gpu.stats();
    for _ in 0..4096 {
        assert_eq!(gpu.frame(|_| Ok(()))?, Receipt::Idle);
    }
    assert_eq!(gpu.stats(), before);
    assert!(before.allocated_sets <= 2 && before.reused_sets > 0);
    println!("4096 static frames: uploads=0 submitted=0");
    let mut render = || {
        gpu.frame(|f| {
            f.pass(target, LoadOp::Load, |p| {
                paint(p, pipe, src, sampler, WHITE)
            })
        })
    };
    for _ in 0..2 {
        let _ = render()?;
    }
    allocations::check("256 native frames x 1 draw", || {
        for _ in 0..256 {
            assert_eq!(render(), Ok(Receipt::OffscreenSubmitted));
        }
    });
    let mut atlas = gpu.texture(SIZE, TextureKind::R8)?;
    let _ = gpu.frame(|f| f.upload_texture(&mut atlas, FULL, &[0; 48]))?;
    let patch = Rect::full([2, 2]);
    allocations::check("256 native R8 patches + sampled draws", || {
        for value in 0..=255 {
            let result = gpu.frame(|f| {
                f.upload_texture(&mut atlas, patch, &[value; 4])?;
                f.pass(target, BLUE, |p| paint(p, pipe, &atlas, sampler, WHITE))
            });
            assert_eq!(result, Ok(Receipt::OffscreenSubmitted));
        }
    });
    let after = gpu.stats();
    assert_eq!(after.submitted - before.submitted, 258 + 257);
    assert_eq!(after.allocated_sets, before.allocated_sets);
    assert_eq!(after.transient_sets, before.transient_sets);
    assert_eq!(after.reused_sets - before.reused_sets, 257);
    assert_eq!(after.uploads - before.uploads, 257);
    println!("steady: 257 transfers reused, no new sets");
    verify(gpu, target, |x, y| {
        if x < 2 && y < 2 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 0, 255]
        }
    })?;
    Ok(())
}

#[cfg(feature = "full")]
fn hidden<'d>(
    gpu: &mut GraphicsDevice<'d>,
    target: &Texture2D<'d>,
) -> Result<pipit_sdl::window::Window, Error> {
    let mut window = coexist::with_gpu()?;
    let audio = pipit_sdl::audio::Pump::open()?;
    let before = gpu.stats();
    let original = window.metrics()?.logical;
    for size in [[160, 96], original] {
        gpu.claim_window(&mut window, |gpu, claim| {
            assert_eq!(gpu.present_frame(claim, None)?, PresentOutcome::Idle);
            let prior = claim.window().metrics()?;
            assert!(claim.set_logical_size([1, -1]).is_err());
            assert_eq!(claim.window().metrics()?, prior);
            claim.set_logical_size(size)?;
            println!("claimed before poll: {:?}", claim.window().metrics()?);
            resize::observe(prior, size, || {
                Ok((claim.poll()?, claim.window().metrics()?))
            })?;
            assert_eq!(
                gpu.present_frame(claim, Some(target))?,
                PresentOutcome::SwapchainUnavailable
            );
            Ok(())
        })?;
    }
    drop(audio);
    assert_eq!(gpu.stats(), before);
    println!("hidden claim/unclaim x2: Idle + SwapchainUnavailable, submitted=0");
    Ok(window)
}
