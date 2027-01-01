use super::*;
use TextureFormat::*;
use TextureUsage::*;
pub const SIZE: [u32; 2] = [8, 8];
pub fn image(
    d: &mut impl GpuDevice,
    format: TextureFormat,
    usage: TextureUsage,
) -> Result<GpuTextureId, Error> {
    d.gpu_texture(TextureDesc {
        size: SIZE,
        format,
        usage,
        samples: SampleCount::One,
    })
}
fn pixels(
    d: &mut impl GpuDevice,
    id: GpuTextureId,
    label: &str,
    expected: [u8; 4],
    tol: u8,
) -> Result<(), Error> {
    let mut bytes = [0; 256];
    d.read_texture(id, &mut bytes)?;
    for (i, px) in bytes.as_chunks::<4>().0.iter().enumerate() {
        assert!(
            px.iter().zip(expected).all(|(x, y)| x.abs_diff(y) <= tol),
            "{label} {i}: {px:?} expected {expected:?}"
        );
    }
    sample(label, &bytes, tol);
    Ok(())
}
pub fn bind(slot: u32, resource: Resource<'_>) -> ComputeBinding<'_> {
    ComputeBinding { slot, resource }
}
pub fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}
pub fn draw(
    f: &mut impl GpuFrame,
    id: CustomPipelineId<'_>,
    program: &Program<'_>,
    target: RenderTargets,
    color: [f32; 4],
    blend: Blend,
    draws: &[DrawStream<'_>],
) -> std::result::Result<(), Error> {
    let data = bytes(&color);
    f.custom_pass(
        id,
        target,
        &CustomDrawPass {
            program,
            vertex: &[],
            fragment: &[bind(0, Resource::Uniform(&data))],
            blend,
            size: SIZE,
            draws,
        },
    )
}
pub fn reference(mode: Blend, s: [f32; 4], d: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|i| match mode {
        Blend::Opaque => s[i],
        Blend::Premultiplied => s[i] + d[i] * (1. - s[3]),
        Blend::Straight => s[i] * if i == 3 { 1. } else { s[3] } + d[i] * (1. - s[3]),
        Blend::Add => s[i] * if i == 3 { s[3] } else { 1. } + d[i],
        Blend::Subtract => d[i] - s[i] * if i == 3 { s[3] } else { 1. },
        Blend::Multiply => s[i] * d[i],
    })
}

pub fn run(d: &mut impl GpuDevice) -> Result<(), Error> {
    let target = image(d, Rgba8Unorm, Color)?;
    let mask = image(d, R8Unorm, Color)?;
    let red = LoadOp::Clear([1., 0., 0., 1.]);
    let _ = d.frame(|f| {
        f.attachment_pass(RenderTargets::new(mask, red))?;
        f.attachment_pass(RenderTargets::new(target, red))
    })?;
    pixels(d, target, "clear RGBA8", [255, 0, 0, 255], 0)?;
    let mut r8 = [0; 64];
    d.read_texture(mask, &mut r8)?;
    assert_eq!(r8, [255; 64]);
    sample("clear R8", &r8, 0);
    let _ = d.frame(|f| f.attachment_pass(RenderTargets::new(target, LoadOp::Load)))?;
    pixels(d, target, "load RGBA8", [255, 0, 0, 255], 0)?;
    transfers(d, target)?;
    let code = [
        "Engine-triangle-position",
        "Fixtures-constant-constant",
        "Fixtures-vertices-streamVertex",
        "Fixtures-lod-lod",
    ]
    .map(code);
    let [vs, fs, stream, lod] = code.each_ref().map(|b| Shader::from_bytes(b).unwrap());
    let flat = program(&vs, &fs);
    for p in [&flat, &program(&stream, &fs), &program(&vs, &lod)] {
        assert!(
            p.select(d.formats())?
                .iter()
                .all(|payload| payload.format == d.format())
        );
    }
    let src = [0.2, 0.1, 0.05, 0.5];
    let dest = [0.4, 0.3, 0.2, 0.6];
    for blend in [
        Blend::Opaque,
        Blend::Premultiplied,
        Blend::Straight,
        Blend::Add,
        Blend::Subtract,
        Blend::Multiply,
    ] {
        let pipe = d.custom_pipeline(
            &flat,
            PipelineDesc {
                blend,
                ..Default::default()
            },
        )?;
        let _ = d.frame(|f| {
            draw(
                f,
                pipe,
                &flat,
                RenderTargets::new(target, LoadOp::Clear(dest)),
                src,
                blend,
                &[DrawStream::procedural(3, 1, Rect::full(SIZE))],
            )
        })?;
        pixels(
            d,
            target,
            &format!("blend {blend:?}"),
            reference(blend, src, dest).map(|v| (v * 255.).round() as u8),
            1,
        )?;
        d.release_custom_pipeline(pipe)?;
    }
    depth(d, target, &program(&stream, &fs))?;
    textures(d, target, &program(&vs, &lod))
}
fn transfers(d: &mut impl GpuDevice, target: GpuTextureId) -> Result<(), Error> {
    let index = d.gpu_buffer(BufferKind::Index16, 6)?;
    let values = [0, 0, 1, 0, 2, 0];
    let index_slot = d.reserve_readback(6)?;
    let rgba_slot = d.reserve_readback(256)?;
    let _ = d.frame(|f| {
        f.write_buffer(index, 0, &values)?;
        f.download_buffer(index.range(), index_slot)?;
        f.download_region(target, Rect::full(SIZE), rgba_slot)
    })?;
    let mut data = [0; 6];
    let mut rgba = [0; 256];
    if !d.map_readback(index_slot, &mut data)? {
        d.map_readback_wait(index_slot, &mut data)?;
    }
    d.map_readback_wait(rgba_slot, &mut rgba)?;
    assert_eq!(data, values);
    assert_eq!(rgba.as_slice(), [255, 0, 0, 255].repeat(64));
    sample("async U16", &data, 0);
    sample("async RGBA8", &rgba, 0);
    data.fill(0);
    d.read_buffer(index.range(), &mut data)?;
    assert_eq!(data, values);
    sample("sync U16", &data, 0);
    d.release_readback(index_slot)?;
    d.release_readback(rgba_slot)?;
    d.release_buffer(index)
}
fn depth(d: &mut impl GpuDevice, target: GpuTextureId, program: &Program<'_>) -> Result<(), Error> {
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
            program,
            PipelineDesc {
                vertex: &[Attribute::Float2],
                instance: &[Attribute::Float4],
                samples,
                depth: DepthTest::GreaterEqual { depth_write: true },
                ..Default::default()
            },
        )?;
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

        for (z, targets, tint, expected) in [
            (-0.25, clear, [1.; 4], [0, 0, 0, 255]),
            (1.25, clear, [1.; 4], [0, 0, 0, 255]),
            (2., clear, [1.; 4], [0, 0, 0, 255]),
            (0.75, clear, [1., 0., 0., 1.], [255, 0, 0, 255]),
            (0.25, load, [0., 1., 0., 1.], [255, 0, 0, 255]),
            (0.9, load, [0., 0., 1., 1.], [0, 0, 255, 255]),
        ] {
            let _ = d.frame(|f| {
                f.write_buffer(inst, 0, &bytes(&[0., 0., z, 0.]))?;
                draw(f, pipe, program, targets, tint, Blend::Opaque, &[stream])
            })?;
            pixels(d, target, &format!("D32 {samples:?} z={z}"), expected, 0)?;
        }
        d.release_custom_pipeline(pipe)?;
    }
    Ok(())
}
fn textures(
    d: &mut impl GpuDevice,
    target: GpuTextureId,
    program: &Program<'_>,
) -> Result<(), Error> {
    let sampler = d.gpu_sampler(Filter::Linear, AddressMode::ClampToEdge)?;
    let pipe = d.custom_pipeline(program, Default::default())?;
    for (format, usage, size, block, levels, expected) in [
        (
            Rgba8Unorm,
            Mipmapped,
            [7, 5],
            [128, 128, 128, 255].repeat(35),
            3,
            [128, 128, 128, 255],
        ),
        (
            Rgba8UnormSrgb,
            Mipmapped,
            [7, 5],
            [128, 128, 128, 255].repeat(35),
            3,
            [55, 55, 55, 255],
        ),
        (
            Bc7Unorm,
            Sampled,
            [4, 4],
            (0x20u128 | (0x3fff << 8) | (0xffff << 50))
                .to_le_bytes()
                .to_vec(),
            1,
            [255, 0, 0, 255],
        ),
        (
            Astc4x4Unorm,
            Sampled,
            [4, 4],
            vec![
                0xfc, 0xfd, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 255, 255,
            ],
            1,
            [0, 0, 0, 255],
        ),
    ] {
        let texture = d.gpu_texture(TextureDesc {
            size,
            usage,
            format,
            samples: SampleCount::One,
        })?;
        let _ = d.frame(|f| f.write_texture(texture, &block))?;
        let mut data = vec![0; block.len()];
        d.read_texture(texture, &mut data)?;
        assert_eq!(data, block);
        for level in 0..levels {
            let lod = bytes(&[level as f32, 0., 0., 0.]);
            let _ = d.frame(|f| {
                f.custom_pass(
                    pipe,
                    RenderTargets::new(target, LoadOp::Clear([0.; 4])),
                    &CustomDrawPass {
                        program,
                        vertex: &[],
                        fragment: &[
                            bind(
                                0,
                                Resource::Sampled {
                                    texture: texture.key(),
                                    sampler: sampler.key(),
                                },
                            ),
                            bind(0, Resource::Uniform(&lod)),
                        ],
                        blend: Blend::Opaque,
                        size: SIZE,
                        draws: &[DrawStream::procedural(3, 1, Rect::full(SIZE))],
                    },
                )
            })?;
            pixels(
                d,
                target,
                &format!("{format:?} LOD{level}"),
                expected,
                u8::from(levels > 1),
            )?;
        }
        d.release_texture(texture)?;
    }
    d.release_sampler(sampler)?;
    d.release_custom_pipeline(pipe)
}
