use pipit_wgpu::*;
use pshd::{Kind, Stage};
mod support;
use support::*;

#[test]
fn ordered_compute_transactions() -> Result {
    let init = layout(Stage::Compute, [1; 3], &[(Kind::WriteBuffer, 0, 4)]);
    let copy = layout(
        Stage::Compute,
        [1; 3],
        &[(Kind::ReadBuffer, 0, 4), (Kind::WriteBuffer, 0, 4)],
    );
    let a = fixture!("initialize", "initialize", &init);
    let b = fixture!("increment", "increment", &init);
    let c = fixture!("copyValue", "copyValue", &copy);
    let init = ComputeKernel::parse(&a, "initialize", &init)?;
    let increment = ComputeKernel::parse(&b, "increment", init.layout())?;
    let copy = ComputeKernel::parse(&c, "copyValue", &copy)?;
    for policy in [ShaderPolicy::ForceWgsl, ShaderPolicy::ForceSpirV] {
        let mut d = GraphicsDevice::new(config(policy))?;
        let pipelines = [
            d.compute_pipeline(&init, &[])?,
            d.compute_pipeline(&increment, &[])?,
            d.compute_pipeline(&copy, &[])?,
        ];
        for p in pipelines {
            assert_eq!(d.compute_format(p)?, policy.formats()[0]);
        }
        let a = d.gpu_buffer(BufferKind::Storage, 4)?;
        let b = d.gpu_buffer(BufferKind::Storage, 4)?;
        let write = ComputeDispatch {
            groups: [1; 3],
            bindings: &[bind(0, Resource::WriteBuffer(a.range()))],
        };
        let copy = ComputeDispatch {
            groups: [1; 3],
            bindings: &[
                bind(0, Resource::ReadBuffer(a.range())),
                bind(0, Resource::WriteBuffer(b.range())),
            ],
        };
        let _ = d.frame(|f| {
            f.dispatch(pipelines[0], &write)?;
            f.dispatch(pipelines[1], &write)?;
            f.dispatch(pipelines[2], &copy)
        })?;
        let mut output = [0; 4];
        d.read_buffer(b.range(), &mut output)?;
        assert_eq!(u32::from_ne_bytes(output), 51);
        let _ = d.frame(|f| {
            f.write_buffer(a, 0, &0u32.to_ne_bytes())?;
            f.dispatch(pipelines[1], &write)?;
            f.dispatch(pipelines[2], &copy)
        })?;
        d.read_buffer(b.range(), &mut output)?;
        assert_eq!(u32::from_ne_bytes(output), 7);
        let before = d.stats().submitted;
        assert!(
            d.frame(|f| {
                f.dispatch(pipelines[0], &write)?;
                let _ = f.write_buffer(a, 1, &[0; 4]);
                Ok(())
            })
            .is_err()
        );
        assert_eq!(d.stats().submitted, before);
        d.read_buffer(b.range(), &mut output)?;
        assert_eq!(u32::from_ne_bytes(output), 7);
        println!(
            "{policy:?} initialize 44, increment +7, copy 51, write/increment/copy 7, sticky rollback PASS"
        );
    }
    Ok(())
}
#[test]
fn sampler_load_images_buffers_and_uniforms() -> Result {
    let abi = layout(
        Stage::Compute,
        [1; 3],
        &[
            (Kind::Sampler, 0, 0),
            (Kind::ReadTexture, 0, 0),
            (Kind::WriteTexture, 0, 0),
            (Kind::WriteBuffer, 0, 16),
            (Kind::WriteBuffer, 1, 4),
            (Kind::Uniform, 0, 16),
            (Kind::Uniform, 1, 16),
        ],
    );
    let code = fixture!("sampleGrid", "sampleGrid", &abi);
    let kernel = ComputeKernel::parse(&code, "sampleGrid", &abi)?;
    let typed_abi = layout(
        Stage::Compute,
        [1; 3],
        &[(Kind::WriteTexture, 0, 0), (Kind::WriteTexture, 1, 0)],
    );
    let typed = fixture!("typed", "typed", &typed_abi);
    let typed = ComputeKernel::parse(&typed, "typed", &typed_abi)?;
    for policy in [ShaderPolicy::ForceWgsl, ShaderPolicy::ForceSpirV] {
        sampled_compute(policy, &kernel, &typed)?;
    }
    Ok(())
}
fn sampled_compute(
    policy: ShaderPolicy,
    kernel: &ComputeKernel<'_>,
    typed: &ComputeKernel<'_>,
) -> Result {
    let mut d = GraphicsDevice::new(config(policy))?;
    let sampled = d.gpu_texture(TextureDesc {
        size: [2, 1],
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::Sampled,
        samples: SampleCount::One,
    })?;
    let factor = image(&mut d, TextureFormat::Rgba8Unorm, TextureUsage::Storage)?;
    let pixels = image(&mut d, TextureFormat::Rgba8Unorm, TextureUsage::Storage)?;
    let mask = image(&mut d, TextureFormat::R8Unorm, TextureUsage::Storage)?;
    let colors = d.gpu_buffer(BufferKind::Storage, 128)?;
    let ids = d.gpu_buffer(BufferKind::Storage, 32)?;
    let sampler = d.gpu_sampler(Filter::Nearest, AddressMode::Repeat)?;
    let p = d.compute_pipeline(
        kernel,
        &[WriteTextureFormat {
            slot: 0,
            format: TextureFormat::Rgba8Unorm,
        }],
    )?;
    let t = d.compute_pipeline(
        typed,
        &[
            WriteTextureFormat {
                slot: 0,
                format: TextureFormat::Rgba8Unorm,
            },
            WriteTextureFormat {
                slot: 1,
                format: TextureFormat::R8Unorm,
            },
        ],
    )?;
    assert_eq!(d.compute_format(p)?, policy.formats()[0]);
    assert_eq!(d.compute_format(t)?, policy.formats()[0]);
    let multiplier = [3u32, 0, 0, 0].map(u32::to_ne_bytes);
    let bias = [7u32, 0, 0, 0].map(u32::to_ne_bytes);
    let bindings = [
        bind(
            0,
            Resource::Sampled {
                texture: sampled.key(),
                sampler: sampler.key(),
            },
        ),
        bind(0, Resource::ReadTexture(factor.key())),
        bind(0, Resource::WriteTexture(pixels.key())),
        bind(0, Resource::WriteBuffer(colors.range())),
        bind(1, Resource::WriteBuffer(ids.range())),
        bind(0, Resource::Uniform(multiplier.as_flattened())),
        bind(1, Resource::Uniform(bias.as_flattened())),
    ];
    let _ = d.frame(|f| {
        f.write_texture(sampled, &[255, 0, 0, 255, 0, 255, 0, 255])?;
        f.write_texture(factor, &[255; 256])?;
        f.write_texture(pixels, &[17, 31, 63, 127].repeat(64))?;
        f.dispatch(
            p,
            &ComputeDispatch {
                groups: [2; 3],
                bindings: &bindings,
            },
        )
    })?;
    let mut grid = [0; 256];
    d.read_texture(pixels, &mut grid)?;
    for (i, pixel) in grid.as_chunks::<4>().0.iter().enumerate() {
        let expected = if i % 8 < 2 && i / 8 < 4 {
            [255, 0, 0, 255]
        } else {
            [17, 31, 63, 127]
        };
        assert_eq!(*pixel, expected, "sampleGrid pixel {i}");
    }

    let _ = d.frame(|f| {
        f.dispatch(
            t,
            &ComputeDispatch {
                groups: [8, 8, 1],
                bindings: &[
                    bind(0, Resource::WriteTexture(factor.key())),
                    bind(1, Resource::WriteTexture(mask.key())),
                ],
            },
        )
    })?;
    let mut values = [0; 32];
    d.read_buffer(ids.range(), &mut values)?;
    assert_eq!(
        std::array::from_fn::<_, 8, _>(|i| u32::from_ne_bytes(values.as_chunks::<4>().0[i])),
        std::array::from_fn::<_, 8, _>(|i| 3 * i as u32 + 7)
    );
    let mut color_values = [0; 128];
    d.read_buffer(colors.range(), &mut color_values)?;
    assert!(
        color_values
            .as_chunks::<16>()
            .0
            .iter()
            .all(|v| *v == bytes(&[1., 0., 0., 1.]).as_slice())
    );
    let mut masks = [0; 64];
    d.read_texture(mask, &mut masks)?;
    assert_eq!(masks, [255; 64]);
    let mut rgba = [0; 256];
    d.read_texture(factor, &mut rgba)?;
    assert!(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .all(|v| *v == [255, 0, 0, 255])
    );
    assert!(
        d.compute_pipeline(
            typed,
            &[
                WriteTextureFormat {
                    slot: 0,
                    format: TextureFormat::R8Unorm
                },
                WriteTextureFormat {
                    slot: 1,
                    format: TextureFormat::Rgba8Unorm
                }
            ]
        )
        .is_err()
    );
    println!("{policy:?} sampleGrid, typed R8/RGBA8, dual storage buffers/uniforms PASS");
    Ok(())
}
