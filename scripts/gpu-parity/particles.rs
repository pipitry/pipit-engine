use super::{code, sample};
use pipit_gpu::*;
use pipit_particles::{
    gpu::{BallisticShaders, Shaders, View},
    *,
};
#[path = "../../extensions/pipit-particles/tests/support/fixture.rs"]
mod fixture;
include!("../../extensions/pipit-particles/tests/metal/motion.rs");

pub fn run(d: &mut impl GpuDevice) -> Result<(), Error> {
    let [vs, fs, ball_v, ball_f] = [
        "Engine-particle-particle_vertex",
        "Engine-particle-particle_fragment",
        "Engine-ballistic-ballistic_vertex",
        "Engine-ballistic-ballistic_fragment",
    ]
    .map(code);
    let [legacy_v, legacy_f] = [
        "Legacy-Engine-ballistic-ballistic_vertex",
        "Legacy-Engine-ballistic-ballistic_fragment",
    ]
    .map(code);
    let (ball_v, ball_f) = if d.format() == pshd::Format::SpirV {
        (&legacy_v, &legacy_f)
    } else {
        (&ball_v, &ball_f)
    };
    let shaders = Shaders::parse(&vs, &fs)?;
    let ballistic = BallisticShaders::parse(ball_v, ball_f)?;
    assert!(BallisticShaders::parse(ball_f, ball_v).is_err());
    assert!(BallisticShaders::parse(&vs, &fs).is_err());
    for p in [shaders.program(), ballistic.program()] {
        assert!(
            p.select(d.formats())?
                .iter()
                .all(|b| b.format == d.format())
        );
    }
    let effect = fixture::effect(fixture::description());
    shaders.with_renderer(d, effect.textures(), 4, |d, renderer| {
        let target = super::core_gpu::image(d, TextureFormat::Rgba8Unorm, TextureUsage::Color)?;
        let dest = [0.4, 0.3, 0.2, 0.6];
        let src = [0.2, 0.1, 0.05, 0.5];
        for (blend, mode) in [
            (BlendMode::Normal, Blend::Premultiplied),
            (BlendMode::Add, Blend::Add),
            (BlendMode::Subtract, Blend::Subtract),
            (BlendMode::Multiply, Blend::Multiply),
        ] {
            let f = ParticleFrame {
                instances: &[ParticleGpuInstance {
                    position: [0.; 2],
                    scale: [2.; 2],
                    uv: [0., 0., 1., 1.],
                    rgba: src,
                    rotation: 0.,
                    blend: blend as u32,
                    texture_slot: 0,
                    linear: 1,
                }],
                batches: &[ParticleBatch {
                    instances: 0..1,
                    texture_slot: 0,
                    blend,
                    basis: [1., 0., 0., 1.],
                }],
                dirty: true,
                evaluated: 1,
            };
            let view = View {
                size: [8; 2],
                targets: RenderTargets::new(target, LoadOp::Clear(dest)),
                world_to_clip: [1., 1., 0., 0.],
            };
            let _ = renderer.submit(d, &f, view)?;
            let mut data = [0; 256];
            d.read_texture(target, &mut data)?;
            let expected =
                super::core_gpu::reference(mode, src, dest).map(|v| (v * 255.).round() as u8);
            for pixel in data.as_chunks::<4>().0 {
                assert!(
                    pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1),
                    "{mode:?} {pixel:?} vs {expected:?}"
                );
            }
            sample(&format!("particle {mode:?}"), &data, 1);
        }
        d.release_texture(target)
    })?;
    for local in [false, true] {
        motion(d, &ballistic.program(), local, |data, time| {
            sample(
                &format!("ballistic local={local} t={time}"),
                data,
                u8::from(local),
            )
        })?;
    }
    Ok(())
}
