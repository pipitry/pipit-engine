use pipit_wgpu::*;
use pshd::{Kind, Shader, Stage};
mod support;
use support::*;

fn reference(mode: Blend, s: [f32; 4], d: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|i| match mode {
        Blend::Opaque => s[i],
        Blend::Premultiplied => s[i] + d[i] * (1. - s[3]),
        Blend::Straight => s[i] * if i == 3 { 1. } else { s[3] } + d[i] * (1. - s[3]),
        Blend::Add => s[i] * if i == 3 { s[3] } else { 1. } + d[i],
        Blend::Subtract => d[i] - s[i] * if i == 3 { s[3] } else { 1. },
        Blend::Multiply => s[i] * d[i],
    })
}
#[test]
fn blend_reference_alpha_square() {
    let s = [0.2, 0.1, 0.05, 0.5];
    let d = [0.4, 0.3, 0.2, 0.6];
    assert_eq!(reference(Blend::Add, s, d), [0.6, 0.4, 0.25, 0.85]);
    let sub = reference(Blend::Subtract, s, d);
    assert!((sub[3] - 0.35).abs() < 1e-6);
}
#[test]
fn blends_uniform_pages_load_and_clipping() -> Result {
    let vl = layout(Stage::Vertex, [0; 3], &[]);
    let fl = layout(Stage::Fragment, [0; 3], &[(Kind::Uniform, 0, 16)]);
    let vb = fixture!("triangle", "position", &vl);
    let fb = fixture!("constant", "constant", &fl);
    let vs = Shader::from_bytes(&vb)?;
    let fs = Shader::from_bytes(&fb)?;
    let program = Program {
        vertex: StageSpec {
            shader: &vs,
            entry: "position",
            layout: &vl,
        },
        fragment: StageSpec {
            shader: &fs,
            entry: "constant",
            layout: &fl,
        },
    };
    for policy in [ShaderPolicy::ForceWgsl, ShaderPolicy::ForceSpirV] {
        let mut d = GraphicsDevice::new(config(policy))?;
        let image = image(&mut d, TextureFormat::Rgba8Unorm, TextureUsage::Color)?;
        let src = [0.2, 0.1, 0.05, 0.5];
        let dest = [0.4, 0.3, 0.2, 0.6];
        let stream = DrawStream::procedural(3, 1, Rect::full(SIZE));
        for blend in [
            Blend::Opaque,
            Blend::Premultiplied,
            Blend::Straight,
            Blend::Add,
            Blend::Subtract,
            Blend::Multiply,
        ] {
            let p = d.custom_pipeline(
                &program,
                PipelineDesc {
                    blend,
                    ..Default::default()
                },
            )?;
            assert_eq!(d.custom_format(p)?, policy.formats()[0]);
            let _ = d.frame(|f| {
                draw(
                    f,
                    p,
                    &program,
                    RenderTargets::new(image, LoadOp::Clear(dest)),
                    src,
                    blend,
                    &[stream],
                )
            })?;
            let expected =
                reference(blend, src, dest).map(|v| (v.clamp(0., 1.) * 255.).round() as u8);
            pixels(&mut d, image, |_, _| expected)?;
            println!("{policy:?} {blend:?} {expected:?}");
        }
        let p = d.custom_pipeline(&program, PipelineDesc::default())?;
        let before = d.metrics();
        let uploads = d.stats().uploads;
        let _ = d.frame(|f| {
            for y in 0..8 {
                for x in 0..8 {
                    let mut draw_stream = stream;
                    draw_stream.scissor = Rect {
                        x,
                        y,
                        width: 1,
                        height: 1,
                    };
                    let target = RenderTargets::new(
                        image,
                        if x == 0 && y == 0 {
                            LoadOp::Clear([0.; 4])
                        } else {
                            LoadOp::Load
                        },
                    );
                    draw(
                        f,
                        p,
                        &program,
                        target,
                        [x as f32 / 7., y as f32 / 7., 0.5, 1.],
                        Blend::Opaque,
                        &[draw_stream],
                    )?;
                }
            }
            Ok(())
        })?;
        assert_eq!(d.metrics().render_passes - before.render_passes, 1);
        assert!(d.metrics().uniform_pages > before.uniform_pages + 1);
        assert_eq!(d.stats().uploads, uploads);
        pixels(&mut d, image, |x, y| {
            [
                (x as f32 * 255. / 7.).round() as u8,
                (y as f32 * 255. / 7.).round() as u8,
                128,
                255,
            ]
        })?;
        let viewport = Rect {
            x: 2,
            y: 1,
            width: 4,
            height: 6,
        };
        let _ = d.frame(|f| {
            draw(
                f,
                p,
                &program,
                RenderTargets {
                    viewport: Some(viewport),
                    ..RenderTargets::new(image, LoadOp::Clear([0.; 4]))
                },
                [1.; 4],
                Blend::Opaque,
                &[stream],
            )
        })?;
        pixels(&mut d, image, |x, y| {
            if (2..6).contains(&x) && (1..7).contains(&y) {
                [255; 4]
            } else {
                [0; 4]
            }
        })?;
        let _ = d.frame(|f| f.attachment_pass(RenderTargets::new(image, LoadOp::Load)))?;
        assert_eq!(d.frame(|_| Ok(()))?, Receipt::Idle);
        println!("{policy:?} dynamic uniform pages, merged Load, viewport/scissor PASS");
    }
    Ok(())
}
#[test]
fn indexed_instanced_depth_and_msaa() -> Result {
    let vl = layout(Stage::Vertex, [0; 3], &[]);
    let fl = layout(Stage::Fragment, [0; 3], &[(Kind::Uniform, 0, 16)]);
    let vb = fixture!("vertices", "streamVertex", &vl);
    let fb = fixture!("constant", "constant", &fl);
    let vs = Shader::from_bytes(&vb)?;
    let fs = Shader::from_bytes(&fb)?;
    let program = Program {
        vertex: StageSpec {
            shader: &vs,
            entry: "streamVertex",
            layout: &vl,
        },
        fragment: StageSpec {
            shader: &fs,
            entry: "constant",
            layout: &fl,
        },
    };
    for policy in [ShaderPolicy::ForceWgsl, ShaderPolicy::ForceSpirV] {
        let mut d = GraphicsDevice::new(config(policy))?;
        let target = image(&mut d, TextureFormat::Rgba8Unorm, TextureUsage::Color)?;
        let vertex = d.gpu_buffer(BufferKind::Vertex, 24)?;
        let inst = d.gpu_buffer(BufferKind::Vertex, 16)?;
        let index = d.gpu_buffer(BufferKind::Index16, 6)?;
        let indices = [0u8, 0, 1, 0, 2, 0];
        let named = IndexStream::from_buffer(&indices, index.range(), IndexFormat::U16)?;
        let stream = DrawStream {
            vertices: vertex.range(),
            vertex_stride: 8,
            indices: Some(named),
            instances: Some(inst.range()),
            instance_stride: 16,
            instance_count: 1,
            scissor: Rect::full(SIZE),
        };
        let positions = bytes(&[-1., -1., 3., -1., -1., 3.]);
        let _ = d.frame(|f| {
            f.write_buffer(vertex, 0, &positions)?;
            f.write_buffer(index, 0, &indices)
        })?;
        for samples in [SampleCount::One, SampleCount::Four] {
            let desc = TextureDesc {
                size: SIZE,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsage::Color,
                samples,
            };
            let color = if samples == SampleCount::One {
                target
            } else {
                d.gpu_texture(desc)?
            };
            let depth = d.gpu_texture(TextureDesc {
                format: TextureFormat::Depth32Float,
                usage: TextureUsage::Depth,
                ..desc
            })?;
            let pipe = d.custom_pipeline(
                &program,
                PipelineDesc {
                    vertex: &[Attribute::Float2],
                    instance: &[Attribute::Float4],
                    samples,
                    depth: DepthTest::GreaterEqual { depth_write: true },
                    ..Default::default()
                },
            )?;
            assert_eq!(d.custom_format(pipe)?, policy.formats()[0]);
            let clear = RenderTargets {
                depth: Some((depth, DepthLoad::Clear(0.))),
                resolve: (samples == SampleCount::Four).then_some(target),
                ..RenderTargets::new(color, LoadOp::Clear([0., 0., 0., 1.]))
            };
            let load = RenderTargets {
                load: LoadOp::Load,
                depth: Some((depth, DepthLoad::Load)),
                ..clear
            };
            for z in [-0.25, 1.25, 2.] {
                let _ = d.frame(|f| {
                    f.write_buffer(inst, 0, &bytes(&[0., 0., z, 0.]))?;
                    draw(
                        f,
                        pipe,
                        &program,
                        clear,
                        [1., 0., 0., 1.],
                        Blend::Opaque,
                        &[stream],
                    )
                })?;
                pixels(&mut d, target, |_, _| [0, 0, 0, 255])?;
            }
            let _ = d.frame(|f| {
                f.write_buffer(inst, 0, &bytes(&[0., 0., 0.75, 0.]))?;
                draw(
                    f,
                    pipe,
                    &program,
                    clear,
                    [1., 0., 0., 1.],
                    Blend::Opaque,
                    &[stream],
                )?;
                f.write_buffer(inst, 0, &bytes(&[0., 0., 0.25, 0.]))?;
                draw(
                    f,
                    pipe,
                    &program,
                    load,
                    [0., 1., 0., 1.],
                    Blend::Opaque,
                    &[stream],
                )
            })?;
            pixels(&mut d, target, |_, _| [255, 0, 0, 255])?;
            let _ = d.frame(|f| {
                f.write_buffer(inst, 0, &bytes(&[0., 0., 0.9, 0.]))?;
                draw(
                    f,
                    pipe,
                    &program,
                    load,
                    [0., 0., 1., 1.],
                    Blend::Opaque,
                    &[stream],
                )
            })?;
            pixels(&mut d, target, |_, _| [0, 0, 255, 255])?;
            println!(
                "{policy:?} {samples:?} 6B indexed, instance stream, reverse-Z clip/store/load PASS"
            );
        }
    }
    Ok(())
}
