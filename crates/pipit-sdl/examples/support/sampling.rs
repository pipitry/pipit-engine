use super::*;

pub(super) fn run(
    gpu: &mut GraphicsDevice<'_>,
    dir: &Path,
    program: &Program<'_>,
    target: GpuTextureId,
) -> Result<(), Error> {
    typed_images(gpu, dir)?;
    let grid = kernel(
        gpu,
        dir,
        "sampleGrid",
        "sampleGrid",
        [1; 3],
        vec![
            slot(Kind::Sampler, 0, 0),
            slot(Kind::ReadTexture, 0, 0),
            slot(Kind::WriteTexture, 0, 0),
            slot(Kind::WriteBuffer, 0, 16),
            slot(Kind::WriteBuffer, 1, 4),
            slot(Kind::Uniform, 0, 16),
            slot(Kind::Uniform, 1, 16),
        ],
        &[WriteTextureFormat {
            slot: 0,
            format: TextureFormat::Rgba8Unorm,
        }],
    )?;
    let pipe = gpu.custom_pipeline(
        program,
        PipelineDesc {
            vertex: &[Attribute::Float2],
            instance: &[Attribute::Uint32],
            ..Default::default()
        },
    )?;
    let sampler = gpu.gpu_sampler(Filter::Nearest, AddressMode::Repeat)?;
    let stream = streams(gpu)?;
    let u16s = [3u16, 0, 1, 2, 0, 2, 3].map(u16::to_ne_bytes);
    let u32s = [3u32, 0, 1, 2, 0, 2, 3].map(u32::to_ne_bytes);
    let white = [1f32.to_ne_bytes(); 4];
    for (format, gray, linear) in [
        (TextureFormat::Rgba8UnormSrgb, 55, 0.21586),
        (TextureFormat::Rgba8Unorm, 128, 128. / 255.),
    ] {
        let texture = gpu.gpu_texture(TextureDesc {
            size: [2, 1],
            usage: TextureUsage::Sampled,
            format,
            ..COLOR
        })?;
        let sample = bind(
            0,
            Resource::Sampled {
                texture: texture.key(),
                sampler: sampler.key(),
            },
        );
        let _ =
            gpu.frame(|f| f.write_texture(texture, [[128, 128, 128, 255], RED].as_flattened()))?;
        let left = [gray, gray, gray, 255];
        sample_grid(gpu, grid, sample, left, linear)?;
        for (kind, width, bytes, index) in [
            (
                BufferKind::Index16,
                2,
                u16s.as_flattened(),
                IndexFormat::U16,
            ),
            (
                BufferKind::Index32,
                4,
                u32s.as_flattened(),
                IndexFormat::U32,
            ),
        ] {
            let indices = gpu.gpu_buffer(kind, bytes.len() as u32)?;
            let range = BufferRange {
                offset: width,
                bytes: width * 6,
                ..indices.range()
            };
            let draw = DrawStream {
                indices: Some(IndexStream::from_buffer(bytes, range, index)?),
                ..stream
            };
            let mut pass = CustomDrawPass {
                program,
                vertex: &[],
                fragment: &[sample, bind(0, Resource::Uniform(white.as_flattened()))],
                blend: Blend::Opaque,
                size: SIZE,
                draws: &[draw],
            };
            let targets = RenderTargets::new(target, CLEAR);
            let _ = gpu.frame(|f| {
                f.write_buffer(indices, 0, bytes)?;
                f.custom_pass(pipe, targets, &pass)
            })?;
            println!("{format:?} + Repeat + Float2/Uint32 + {index:?} byte offset {width}");
            pixels(gpu, target, |x| if x < 4 { left } else { RED })?;
            // A stale low CPU maximum cannot authorize out-of-bounds GPU
            // indices. Even ignoring the error must cancel the whole frame.
            assert!(
                gpu.frame(|f| {
                    f.write_buffer(indices, 0, &[255; 28][..bytes.len()])?;
                    assert!(f.custom_pass(pipe, targets, &pass).is_err());
                    Ok(())
                })
                .is_err()
            );
            clipped(gpu, target, pipe, &pass, left)?;
            let feedback = [
                bind(
                    0,
                    Resource::Sampled {
                        texture: target.key(),
                        sampler: sampler.key(),
                    },
                ),
                pass.fragment[1],
            ];
            pass.fragment = &feedback;
            assert!(gpu.frame(|f| f.custom_pass(pipe, targets, &pass)).is_err());
            gpu.release_buffer(indices)?;
        }
        gpu.release_texture(texture)?;
    }
    compressed(gpu)
}

fn typed_images(gpu: &mut GraphicsDevice<'_>, dir: &Path) -> Result<(), Error> {
    use TextureFormat::{R8Unorm, Rgba8Unorm};
    let pipe = kernel(
        gpu,
        dir,
        "typed",
        "typed",
        [1; 3],
        vec![
            slot(Kind::WriteTexture, 0, 0),
            slot(Kind::WriteTexture, 1, 0),
        ],
        &[
            WriteTextureFormat {
                slot: 1,
                format: R8Unorm,
            },
            WriteTextureFormat {
                slot: 0,
                format: Rgba8Unorm,
            },
        ],
    )?;
    let desc = TextureDesc {
        usage: TextureUsage::Storage,
        ..COLOR
    };
    let color = gpu.gpu_texture(desc)?;
    let mask = gpu.gpu_texture(TextureDesc {
        format: R8Unorm,
        ..desc
    })?;
    let record = |f: &mut Frame<'_, '_>, a: GpuTextureId, b: GpuTextureId| {
        f.dispatch(
            pipe,
            &ComputeDispatch {
                groups: [SIZE[0], SIZE[1], 1],
                bindings: &[
                    bind(0, Resource::WriteTexture(a.key())),
                    bind(1, Resource::WriteTexture(b.key())),
                ],
            },
        )
    };
    let valid = |f: &mut Frame<'_, '_>| record(f, color, mask);
    for _ in 0..3 {
        let _ = gpu.frame(valid)?;
    }
    allocations::check("1000 native RGBA8 + R8 write frames", || {
        for _ in 0..1000 {
            let _ = gpu.frame(valid).unwrap();
        }
    });
    assert_eq!(
        gpu.frame(|f| record(f, mask, color)),
        Err(Error::Graphics("write texture format mismatch"))
    );
    pixels(gpu, color, |_| RED)?;
    let mut bytes = [0; 32];
    gpu.read_texture(mask, &mut bytes)?;
    assert_eq!(bytes, [255; 32]);
    println!("typed images: RGBA8 red, R8 255, swapped slots rejected");
    Ok(())
}

fn clipped(
    gpu: &mut GraphicsDevice<'_>,
    target: GpuTextureId,
    pipe: CustomPipelineId<'_>,
    pass: &CustomDrawPass<'_>,
    left: [u8; 4],
) -> Result<(), Error> {
    let targets = RenderTargets::new(target, CLEAR);
    let mut pass = *pass;
    let draw = pass.draws[0];
    let viewport = Rect {
        x: 2,
        width: 4,
        ..FULL
    };
    let clipped = [DrawStream {
        scissor: Rect {
            x: 3,
            width: 4,
            ..FULL
        },
        ..draw
    }];
    pass.draws = &clipped;
    let _ = gpu.frame(|f| {
        f.custom_pass(
            pipe,
            RenderTargets {
                viewport: Some(viewport),
                ..targets
            },
            &pass,
        )
    })?;
    pixels(gpu, target, |x| match x {
        3 => left,
        4 | 5 => RED,
        _ => BLACK,
    })?;
    Ok(())
}

fn streams(gpu: &mut GraphicsDevice<'_>) -> Result<DrawStream<'static>, Error> {
    let vertices = gpu.gpu_buffer(BufferKind::Vertex, 40)?;
    let instances = gpu.gpu_buffer(BufferKind::Vertex, 12)?;
    let positions = [42f32, 42., 0., -1., 1., -1., 1., 1., 0., 1.].map(f32::to_ne_bytes);
    let labels = [99u32, 0, 1].map(u32::to_ne_bytes);
    let stream = DrawStream {
        vertices: BufferRange {
            offset: 8,
            bytes: 32,
            ..vertices.range()
        },
        vertex_stride: 8,
        instances: Some(BufferRange {
            offset: 4,
            bytes: 8,
            ..instances.range()
        }),
        instance_stride: 4,
        instance_count: 2,
        indices: None,
        scissor: FULL,
    };
    let _ = gpu.frame(|f| {
        f.write_buffer(vertices, 0, positions.as_flattened())?;
        f.write_buffer(instances, 0, labels.as_flattened())
    })?;
    Ok(stream)
}

fn sample_grid(
    gpu: &mut GraphicsDevice<'_>,
    pipe: ComputePipelineId,
    sample: ComputeBinding<'_>,
    pixel: [u8; 4],
    linear: f32,
) -> Result<(), Error> {
    let factor = gpu.gpu_texture(TextureDesc {
        size: [1; 2],
        usage: TextureUsage::Storage,
        ..COLOR
    })?;
    let output = gpu.gpu_texture(TextureDesc {
        size: [2, 4],
        usage: TextureUsage::Storage,
        ..COLOR
    })?;
    let floats = storage(gpu, 128)?;
    let ids = storage(gpu, 32)?;
    let multiplier = [3u32.to_ne_bytes(); 4];
    let bias = [1u32.to_ne_bytes(); 4];
    let cmd = ComputeDispatch {
        groups: [2; 3],
        bindings: &[
            sample,
            bind(0, Resource::ReadTexture(factor.key())),
            bind(0, Resource::WriteTexture(output.key())),
            write(floats),
            bind(1, Resource::WriteBuffer(ids.range())),
            bind(0, Resource::Uniform(multiplier.as_flattened())),
            bind(1, Resource::Uniform(bias.as_flattened())),
        ],
    };
    let dispatch = |f: &mut Frame<'_, '_>| {
        f.write_texture(factor, &[255; 4])?;
        f.dispatch(pipe, &cmd)
    };
    assert!(
        gpu.frame(|f| {
            dispatch(f)?;
            Err(Error::InvalidDispatch)
        })
        .is_err()
    );
    let mut rgba = [[0u8; 4]; 8];
    assert!(gpu.read_texture(output, rgba.as_flattened_mut()).is_err());
    let _ = gpu.frame(dispatch)?;
    gpu.read_texture(output, rgba.as_flattened_mut())?;
    assert_eq!(rgba, [pixel; 8]);
    let mut data = [[0; 4]; 32];
    gpu.read_buffer(floats.range(), data.as_flattened_mut())?;
    let actual = data.map(f32::from_ne_bytes);
    let mut words = [[0; 4]; 8];
    gpu.read_buffer(ids.range(), words.as_flattened_mut())?;
    let xyz = words.map(u32::from_ne_bytes);
    println!(
        "2x2x2 grid: float {:?}, texture {pixel:?}, uint {xyz:?}",
        &actual[..4]
    );
    assert_eq!(xyz, [1, 4, 7, 10, 13, 16, 19, 22]);
    for &[r, g, b, a] in actual.as_chunks::<4>().0 {
        assert_eq!([g, b, a], [r, r, 1.]);
        assert!((r - linear).abs() < 0.001);
    }
    Ok(())
}

fn compressed(gpu: &mut GraphicsDevice<'_>) -> Result<(), Error> {
    use TextureFormat::*;
    for format in [Bc7Unorm, Bc7UnormSrgb, Astc4x4Unorm, Astc4x4UnormSrgb] {
        let desc = TextureDesc {
            size: [4; 2],
            format,
            usage: TextureUsage::Sampled,
            ..COLOR
        };
        match gpu.gpu_texture(desc) {
            Ok(id) => {
                let _ = gpu.frame(|f| f.write_texture(id, &[42; 16]))?;
                let mut block = [0; 16];
                gpu.read_texture(id, &mut block)?;
                assert_eq!(block, [42; 16]);
                println!("{format:?}: block round trip");
            }
            Err(Error::Driver { detail, .. }) if detail.contains("unsupported texture format") => {
                println!("{format:?}: {detail}")
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
