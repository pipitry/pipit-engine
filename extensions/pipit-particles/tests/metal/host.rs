#[path = "../support/fixture.rs"]
mod fixture;
use pipit_particles::{sdl::BallisticShaders, *};
use pipit_sdl::{Error, Resource, graphics::*};

const SIZE: [u32; 2] = [160, 96];
const ORIGIN: [f32; 2] = [16., 16.];
const PROJECTION: [f32; 4] = [2. / 160., 2. / 96., -1., 1.];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn main() -> Result<(), Error> {
    let [vs, fs] =
        ["vertex", "fragment"].map(|s| std::fs::read(format!("ballistic_{s}.pshd")).unwrap());
    let shaders = BallisticShaders::parse(&vs, &fs)?;
    assert!(BallisticShaders::parse(&fs, &vs).is_err());
    let program = shaders.program();
    for format in [pshd::Format::SpirV, pshd::Format::Msl, pshd::Format::Dxil] {
        program.select(&[format])?;
    }
    GraphicsDevice::with(&program, 1 << 18, |gpu| {
        assert_eq!((gpu.driver(), gpu.format()), ("metal", pshd::Format::Msl));
        for local in [false, true] {
            motion(gpu, &program, local)?;
        }
        Ok(())
    })
}

fn simulation(local: bool) -> Simulation {
    let mut d = fixture::description();
    d.pixels_per_unit = 1.;
    d.duration = 2.;
    let e = &mut d.emitters[0];
    e.local_coords = local;
    e.capacity = 1;
    e.cycle = 2.;
    e.scale_curve.fill(1.);
    let Initializer::Standard {
        speed,
        lifetime,
        gravity,
        texture_size,
        color,
        ..
    } = &mut e.initializer
    else {
        unreachable!()
    };
    *speed = [120.; 2];
    *lifetime = [2.; 2];
    *gravity = [0., 200.];
    *texture_size = [8.; 2];
    *color = [1., 0., 0., 1.];
    if local {
        // Exercise nonconstant knots and the local basis separately from the world probe.
        e.scale_curve = vec![1., 0.5, 1., 1., 1.];
        e.color_curve = vec![[1.; 4], [0.; 4], [1.; 4]];
        e.transform = [1., 0., 0., 2., 3., 4.];
    }
    Simulation::new(fixture::effect(d), 42, vec![], [ORIGIN[0], -ORIGIN[1]]).unwrap()
}

fn motion(gpu: &mut GraphicsDevice<'_>, program: &Program<'_>, local: bool) -> Result<(), Error> {
    let mut sim = simulation(local);
    let desc = TextureDesc {
        size: SIZE,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::Color,
        samples: SampleCount::One,
    };
    let target = gpu.gpu_texture(desc)?;
    let image = gpu.gpu_texture(TextureDesc {
        size: [1, 1],
        usage: TextureUsage::Sampled,
        ..desc
    })?;
    let sampler = gpu.gpu_sampler(Filter::Nearest, AddressMode::ClampToEdge)?;
    let blend = Blend::Premultiplied;
    let pipe = gpu.custom_pipeline(
        program,
        PipelineDesc {
            blend,
            ..Default::default()
        },
    )?;
    let initial = sim.ballistic_draw(0, PROJECTION, true).unwrap();
    let seeds = gpu.gpu_buffer(BufferKind::Storage, initial.seed_bytes().len() as u32)?;
    let curves = gpu.gpu_buffer(BufferKind::Storage, initial.curve_bytes().len() as u32)?;
    let _ = gpu.frame(|cmd| {
        cmd.write_texture(image, &[255; 4])?;
        cmd.write_buffer(seeds, 0, initial.seed_bytes())?;
        cmd.write_buffer(curves, 0, initial.curve_bytes())
    })?;
    let uploads = gpu.stats().uploads;
    let mut pixels = vec![[0; 4]; (SIZE[0] * SIZE[1]) as usize];
    for (dt, moved) in [(0.2, 0.), (0.3, 30.)] {
        let clock = ParticleClocks {
            game_dt: 0.,
            preview_dt: dt,
        };
        sim.advance(
            clock.delta(ParticleClockId::Preview),
            [ORIGIN[0] + moved, -ORIGIN[1]],
        )
        .unwrap();
        let draw = sim.ballistic_draw(0, PROJECTION, true).unwrap();
        assert_eq!(draw.revision, 1);
        let _ = gpu.frame(|cmd| {
            cmd.custom_pass(
                pipe,
                RenderTargets::new(target, LoadOp::Clear([0., 0., 0., 1.])),
                &CustomDrawPass {
                    program,
                    size: SIZE,
                    blend,
                    vertex: &[
                        DrawBinding {
                            slot: 0,
                            resource: Resource::ReadBuffer(seeds.range()),
                        },
                        DrawBinding {
                            slot: 1,
                            resource: Resource::ReadBuffer(curves.range()),
                        },
                        DrawBinding {
                            slot: 0,
                            resource: Resource::Uniform(draw.params.bytes()),
                        },
                    ],
                    fragment: &[DrawBinding {
                        slot: 0,
                        resource: Resource::Sampled {
                            texture: image.key(),
                            sampler: sampler.key(),
                        },
                    }],
                    draws: &[DrawStream::procedural(6, 1, Rect::full(SIZE))],
                },
            )
        })?;
        gpu.read_texture(target, pixels.as_flattened_mut())?;
        assert_eq!(gpu.stats().uploads, uploads);
        check(&pixels, sim.time as f32, moved, local);
    }
    gpu.release_buffer(seeds)?;
    gpu.release_buffer(curves)?;
    gpu.release_texture(target)?;
    gpu.release_texture(image)?;
    gpu.release_sampler(sampler)?;
    gpu.release_custom_pipeline(pipe)
}

fn check(pixels: &[[u8; 4]], t: f32, moved: f32, local: bool) {
    let x = ORIGIN[0] + 120. * t;
    let y = 100. * t * t;
    let (x, y, half, height, red) = if local {
        (
            x + moved + 3.,
            ORIGIN[1] + 2. * y + 4.,
            4. * (1. - t),
            8. * (1. - t),
            255. * (1. - t).powi(2),
        )
    } else {
        (x, ORIGIN[1] + y, 4., 4., 255.)
    };
    let at = |x: f32, y: f32| pixels[y as usize * SIZE[0] as usize + x as usize];
    let origin = at(ORIGIN[0], ORIGIN[1]);
    assert_eq!(origin, BLACK);
    let mut max_delta = 0;
    for (i, rgba) in pixels.iter().enumerate() {
        let dx = (i % SIZE[0] as usize) as f32 + 0.5 - x;
        let dy = (i / SIZE[0] as usize) as f32 + 0.5 - y;
        let expected = if dx.abs() < half && dy.abs() < height {
            [red.round() as u8, 0, 0, 255]
        } else {
            BLACK
        };
        for (actual, value) in rgba.iter().zip(expected) {
            max_delta = max_delta.max(actual.abs_diff(value));
        }
    }
    println!(
        "Metal local={local} t={t} anchor_delta={moved} center=({x},{y}) {:?}, origin={origin:?}, max_delta={max_delta}, uploads=0",
        at(x, y)
    );
    assert!(max_delta <= if local { 1 } else { 0 });
}
