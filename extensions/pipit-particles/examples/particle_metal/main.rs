//! SDL main-thread verification: use the offline packages described in the README.
#[path = "../../tests/support/fixture.rs"]
mod fixture;
#[path = "../../tests/support/probe.rs"]
mod probe;
use pipit_particles::{
    sdl::{Renderer, Shaders, View},
    *,
};
use pipit_sdl::{Error, Receipt, graphics::*};
use std::hint::black_box;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::path::PathBuf::from(std::env::args_os().nth(1).expect("PSHD directory"));
    let vs = std::fs::read(out.join("particle_vertex.pshd"))?;
    let fs = std::fs::read(out.join("particle_fragment.pshd"))?;
    let shader = Shaders::parse(&vs, &fs)?;
    let images = ParticleEffect::new(
        fixture::description(),
        vec![
            fixture::png_rgba([128, 128, 128, 170]),
            fixture::png_rgba([128, 192, 255, 170]),
        ],
    )?;
    GraphicsDevice::with(&shader.program(), 256 * 1024, |device| {
        let driver = device.driver();
        let payload = device.format();
        println!("driver={driver} payload={payload:?}");
        assert_eq!((driver, payload), ("metal", pshd::Format::Msl));
        let size = [16, 8];
        let target = device.gpu_texture(TextureDesc {
            size,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage::Color,
            samples: SampleCount::One,
        })?;
        let view = View {
            targets: RenderTargets::new(target, LoadOp::Clear([0.; 4])),
            size,
            world_to_clip: [0.125, 0.25, 0., 0.],
        };
        shader.with_renderer(device, images.textures(), 2_000, |gpu, renderer| {
            blends(gpu, renderer, view)?;
            lifecycle(gpu, renderer, view)?;
            motion(gpu, renderer, view)?;
            steady(gpu, renderer, view)
        })
    })?;
    Ok(())
}

fn stream(description: EffectDescription) -> ParticleBatchEmitter {
    let asset = fixture::effect(description);
    let sim = Simulation::new(asset, 9, Vec::new(), [0.; 2]).unwrap();
    ParticleBatchEmitter::new(sim, ParticleClockId::Game, 2000).unwrap()
}

fn tick(game_dt: f32) -> ParticleClocks {
    ParticleClocks {
        game_dt,
        ..Default::default()
    }
}

fn single(velocity: f32, size: [f32; 2], color: [f32; 4]) -> EffectDescription {
    let mut effect = fixture::description();
    effect.pixels_per_unit = 1.;
    let e = &mut effect.emitters[0];
    e.capacity = 1;
    e.scale_curve.fill(1.);
    e.local_coords = true;
    let Initializer::Standard {
        speed,
        gravity,
        texture_size,
        color: initial,
        ..
    } = &mut e.initializer
    else {
        unreachable!()
    };
    *speed = [velocity; 2];
    *gravity = [0.; 2];
    *texture_size = size;
    *initial = color;
    effect
}

fn blends(
    gpu: &mut GraphicsDevice<'_>,
    renderer: &mut Renderer<'_>,
    mut view: View,
) -> Result<(), Error> {
    use BlendMode::*;
    let mut data = single(0., [4., 8.], [3., 2., 0.8, 0.5]);
    data.linear = true;
    let base = data.emitters.pop().unwrap();
    // sRGB(128) -> 0.21586 linear, multiplied by HDR tint and 1/3 alpha.
    // On D=(150,120,90,153): S + 2D/3, D +/- (S.rgb,S.a^2), D*S.
    let cases = [
        (Normal, [155, 117, 75, 187]),
        (Add, [205, 157, 105, 181]),
        (Subtract, [95, 83, 75, 125]),
        (Multiply, [32, 17, 5, 51]),
    ];
    for (i, (blend, _)) in cases.into_iter().enumerate() {
        let mut e = base.clone();
        e.name = format!("{blend:?}");
        e.blend = blend;
        e.transform[4] = i as f32 * 4. - 6.;
        data.emitters.push(e);
    }
    let mut effect = stream(data);
    view.targets.load = LoadOp::Clear([150., 120., 90., 153.].map(|x| x / 255.));
    let before = gpu.stats();
    let first = effect.emit_instances(&tick(0.), [0.; 2]).unwrap();
    assert_eq!(first.batches.len(), 4);
    assert_eq!(first.instances[0].rgba, [1.5, 1., 0.4, 0.5]);
    // Reject the attachment *after* recording the first upload. The emitter
    // now says clean, but no submission acknowledged its bytes.
    assert!(
        renderer
            .submit(
                gpu,
                &first,
                View {
                    size: [15, 8],
                    ..view
                }
            )
            .is_err()
    );
    assert_eq!(gpu.stats().uploads, before.uploads);
    assert_eq!(gpu.stats().submitted, before.submitted);
    for dt in [0., 0.25, 0.] {
        let current = effect.emit_instances(&tick(dt), [0.; 2]).unwrap();
        assert!(!current.dirty && current.evaluated == 0);
        assert_eq!(
            renderer.submit(gpu, &current, view)?,
            Receipt::OffscreenSubmitted
        );
        assert_eq!(gpu.stats().uploads, before.uploads + 1);
    }
    let mut actual = [[0u8; 4]; 128];
    gpu.read_texture(view.targets.color, actual.as_flattened_mut())?;
    for (i, (mode, expected)) in cases.into_iter().enumerate() {
        for row in actual.as_chunks::<16>().0 {
            assert_eq!(row[i * 4..i * 4 + 4], [expected; 4], "{mode:?}");
        }
        println!("{mode:?} base={i} pixel={expected:?} matched 32/32");
    }
    let done = effect.emit_instances(&tick(0.75), [0.; 2]).unwrap();
    assert_eq!(renderer.submit(gpu, &done, view)?, Receipt::Idle);
    assert_eq!(effect.simulation().state, InstanceState::Completed);
    println!("retry=1 upload; stationary=0 frozen=0; expired=idle");
    Ok(())
}

// One draw, two separate birth times. When the second quad dies, its bytes
// are still resident: the shorter instance count alone must hide it.
fn lifecycle(
    gpu: &mut GraphicsDevice<'_>,
    renderer: &mut Renderer<'_>,
    view: View,
) -> Result<(), Error> {
    let mut data = single(0., [4.; 2], [1.; 4]);
    data.emitters[0].transform[4] = -4.;
    let mut short = data.emitters[0].clone();
    short.name = "short".into();
    short.start_delay = 0.25;
    short.transform[4] = 4.;
    let Initializer::Standard { lifetime, .. } = &mut short.initializer else {
        unreachable!()
    };
    *lifetime = [0.25; 2];
    data.emitters.push(short);
    let mut source = stream(data);
    let start = gpu.stats().uploads;
    for (dt, count, writes) in [(0., 1, 1), (0.25, 2, 2), (0.25, 1, 2)] {
        let live = source.emit_instances(&tick(dt), [0.; 2]).unwrap();
        assert_eq!(live.batches.len(), 1);
        assert_eq!(live.batches[0].instances, 0..count);
        let _ = renderer.submit(gpu, &live, view)?;
        assert_eq!(gpu.stats().uploads - start, writes);
        let mut rgba = [[0; 4]; 128];
        gpu.read_texture(view.targets.color, rgba.as_flattened_mut())?;
        for (i, value) in rgba.into_iter().enumerate() {
            let visible = (2..6).contains(&(i / 16))
                && (2..6).contains(&(i % 8))
                && (i % 16 < 8 || count == 2);
            assert_eq!(value, if visible { [37, 37, 37, 170] } else { [0; 4] });
        }
    }
    println!("one run 1->2->1 instances: 384/384, shrink uploads=0");
    Ok(())
}

fn motion(
    gpu: &mut GraphicsDevice<'_>,
    renderer: &mut Renderer<'_>,
    view: View,
) -> Result<(), Error> {
    let mut data = single(8., [2.; 2], [0.5; 4]);
    data.emitters[0].stretch = [0., 0.25, 3.];
    let mut emitter = stream(data);
    emitter.set_texture_frame(0, 1, [0., 0., 1., 1.]).unwrap();
    // +X motion stretches Y to 6, then turns it horizontal. Moving the local
    // anchor during pause moves the output without advancing the clock.
    for (dt, anchor, x, y) in [(0.25, [-2., 1.], 5, 2), (0., [0., -1.], 7, 4)] {
        let frame = emitter.emit_instances(&tick(dt), anchor).unwrap();
        assert_eq!(frame.instances[0].scale, [2., 6.]);
        assert!((frame.instances[0].rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        let _ = renderer.submit(gpu, &frame, view)?;
        let mut pixels = [[0; 4]; 128];
        gpu.read_texture(view.targets.color, pixels.as_flattened_mut())?;
        for (i, pixel) in pixels.into_iter().enumerate() {
            let inside = (x..x + 6).contains(&(i % 16)) && (y..y + 2).contains(&(i / 16));
            assert_eq!(
                pixel,
                if inside { [4, 10, 18, 85] } else { [0; 4] },
                "anchor={anchor:?} pixel={i}"
            );
        }
    }
    println!("sRGB tint, slot 1, stretch x3, rotation, moving paused anchor: 256/256");
    Ok(())
}

fn steady(
    gpu: &mut GraphicsDevice<'_>,
    renderer: &mut Renderer<'_>,
    view: View,
) -> Result<(), Error> {
    let mut data = fixture::description();
    data.duration = 0.;
    let e = &mut data.emitters[0];
    e.capacity = 2000;
    e.one_shot = false;
    e.cycle = 0.5;
    let mut emitter = stream(data);
    let step = tick(1. / 64.);
    let start = gpu.stats();
    let mut advance = |dt: &ParticleClocks| {
        let live = emitter.emit_instances(dt, [0.; 2]).unwrap();
        assert_eq!((live.instances.len(), live.evaluated), (2000, 2000));
        assert_eq!(
            renderer.submit(gpu, &live, view).unwrap(),
            Receipt::OffscreenSubmitted
        );
    };
    advance(&step);
    let control = probe::allocations(|| {
        black_box(Vec::from(black_box([0u8; 64])));
    });
    let active = probe::allocations(|| {
        for _ in 0..256 {
            advance(&step);
        }
    });
    let before = gpu.stats().uploads;
    assert_eq!(before - start.uploads, 257); // warm-up and every moving frame
    let paused = probe::allocations(|| {
        for _ in 0..256 {
            let frame = emitter.emit_instances(&tick(0.), [0.; 2]).unwrap();
            assert_eq!(frame.evaluated, 0);
            let _ = renderer.submit(gpu, &frame, view).unwrap();
        }
    });
    assert_eq!(gpu.stats().uploads, before);
    assert_eq!(gpu.stats().submitted - start.submitted, 513);
    println!(
        "2000 x 256: control={control} active_alloc={active} frozen_alloc={paused} frozen_uploads=0"
    );
    assert!(control > 0);
    assert_eq!((active, paused), (0, 0));
    Ok(())
}
