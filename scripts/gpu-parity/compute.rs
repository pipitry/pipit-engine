use super::core_gpu::{bind, bytes, image};
use super::*;
pub fn run(d: &mut impl GpuDevice) -> Result<(), Error> {
    order(d)?;
    let abi = layout(
        Stage::Compute,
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
    let code = code("Engine-sampleGrid-sampleGrid");
    let kernel = ComputeKernel::parse(&code, "sampleGrid", &abi)?;
    let typed_abi = layout(
        Stage::Compute,
        &[(Kind::WriteTexture, 0, 0), (Kind::WriteTexture, 1, 0)],
    );
    let typed = super::code("Engine-typed-typed");
    let typed = ComputeKernel::parse(&typed, "typed", &typed_abi)?;
    for k in [&kernel, &typed] {
        assert_eq!(k.select(d.formats())?.format, d.format());
    }
    sampled(d, &kernel, &typed)
}
fn sampled(
    d: &mut impl GpuDevice,
    kernel: &ComputeKernel<'_>,
    typed: &ComputeKernel<'_>,
) -> Result<(), Error> {
    let sampled = d.gpu_texture(TextureDesc {
        size: [2, 1],
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::Sampled,
        samples: SampleCount::One,
    })?;
    let factor = image(d, TextureFormat::Rgba8Unorm, TextureUsage::Storage)?;
    let pixels = image(d, TextureFormat::Rgba8Unorm, TextureUsage::Storage)?;
    let mask = image(d, TextureFormat::R8Unorm, TextureUsage::Storage)?;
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
    sample("sampleGrid pixels 2x4 and sentinel", &grid, 0);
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
    sample("sampleGrid IDs", &values, 0);
    sample("sampleGrid colors", &color_values, 0);
    sample("typed R8", &masks, 0);
    sample("typed RGBA8", &rgba, 0);
    Ok(())
}
fn order(d: &mut impl GpuDevice) -> Result<(), Error> {
    let mut pipes = Vec::new();
    for name in ["initialize", "increment", "copyValue"] {
        let mut kinds = vec![(Kind::WriteBuffer, 0, 16)];
        if name == "copyValue" {
            kinds.insert(0, (Kind::ReadBuffer, 0, 16));
        }
        let data = code(&format!("Engine-order-{name}"));
        let k = ComputeKernel::parse(&data, name, &layout(Stage::Compute, &kinds))?;
        assert_eq!(k.select(d.formats())?.format, d.format());
        pipes.push(d.compute_pipeline(&k, &[])?);
    }
    let a = d.gpu_buffer(BufferKind::Storage, 16)?;
    let b = d.gpu_buffer(BufferKind::Storage, 16)?;
    let op = ComputeDispatch {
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
    for expected in [44u32, 7] {
        let _ = d.frame(|f| {
            if expected == 44 {
                f.dispatch(pipes[0], &op)?;
                f.dispatch(pipes[1], &op)?;
            } else {
                f.write_buffer(a, 0, bytemuck::cast_slice(&[5u32, 0, 0, 0]))?;
            }
            f.dispatch(pipes[1], &op)?;
            f.dispatch(pipes[2], &copy)
        })?;
        let mut output = [0; 16];
        d.read_buffer(b.range(), &mut output)?;
        assert_eq!(
            output.as_slice(),
            bytemuck::cast_slice::<_, u8>(&[expected, 0, 0, 0])
        );
        sample(&format!("order {expected}"), &output, 0);
    }
    Ok(())
}
