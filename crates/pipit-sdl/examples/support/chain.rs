use super::*;

const ORDER: [u32; 8] = [1, 0, 2, 2, 3, 4, 5, 6];
const COLORS: [[f32; 4]; 7] = [
    [0., 1., 0., 1.],
    [1., 0., 0., 1.],
    [0., 0., 1., 1.],
    [2., 3., 4., 5.],
    [-1., -2., -3., -4.],
    [0.5; 4],
    [16.; 4],
];

struct Panels<'a> {
    program: &'a Program<'a>,
    palette: GpuBufferId,
    factor: GpuBufferId,
    blend: Blend,
}

impl Panels<'_> {
    fn draw(
        &self,
        frame: &mut Frame<'_, '_>,
        pipe: CustomPipelineId<'_>,
        targets: RenderTargets,
        params: [f32; 4],
    ) -> Result<(), Error> {
        let config = params.map(f32::to_ne_bytes);
        let tint = match self.blend {
            Blend::Opaque => [1f32; 4],
            Blend::Straight => [1., 1., 1., 0.5],
            Blend::Premultiplied | Blend::Add | Blend::Subtract | Blend::Multiply => [0.5; 4],
        }
        .map(f32::to_ne_bytes);
        let pass = CustomDrawPass {
            program: self.program,
            vertex: &[
                read(self.palette),
                bind(0, Resource::Uniform(config.as_flattened())),
            ],
            fragment: &[
                read(self.factor),
                bind(0, Resource::Uniform(tint.as_flattened())),
            ],
            blend: self.blend,
            size: SIZE,
            draws: &[DrawStream::procedural(6, params[3] as u32, FULL)],
        };
        frame.custom_pass(pipe, targets, &pass)
    }
}

pub(super) fn run(
    gpu: &mut GraphicsDevice<'_>,
    dir: &Path,
    program: &Program<'_>,
    target: GpuTextureId,
) -> Result<(), Error> {
    let gather = kernel(
        gpu,
        dir,
        "indexed",
        "gatherValues",
        [8, 4, 1],
        vec![
            slot(Kind::ReadBuffer, 0, 4),
            slot(Kind::ReadBuffer, 1, 32),
            slot(Kind::WriteBuffer, 0, 16),
            slot(Kind::Uniform, 0, 16),
        ],
        &[],
    )?;
    let copy = kernel(
        gpu,
        dir,
        "copy",
        "copyValues",
        [8, 1, 1],
        vec![
            slot(Kind::ReadBuffer, 0, 16),
            slot(Kind::WriteBuffer, 0, 16),
        ],
        &[],
    )?;
    let indices = storage(gpu, 32)?;
    let records = storage(gpu, 224)?;
    let output = storage(gpu, 128)?;
    let copied = storage(gpu, 128)?;
    let factor = storage(gpu, 16)?;
    let limits = [0u32, 8, 3, 0].map(u32::to_ne_bytes);
    let inputs = [
        read(indices),
        bind(1, Resource::ReadBuffer(records.range())),
        write(output),
        bind(0, Resource::Uniform(limits.as_flattened())),
    ];
    let panels = Panels {
        program,
        palette: output,
        factor,
        blend: Blend::Opaque,
    };
    let pipe = gpu.custom_pipeline(program, PipelineDesc::default())?;
    let targets = RenderTargets::new(target, CLEAR);
    let mut data = Vec::new();
    for (i, color) in COLORS.iter().enumerate() {
        data.extend(color.iter().flat_map(|f| f.to_ne_bytes()));
        data.extend(
            [if i < 3 { 5u32 } else { 6 }, 0, 0, 0]
                .into_iter()
                .flat_map(u32::to_ne_bytes),
        );
    }
    let record = |frame: &mut Frame<'_, '_>| {
        frame.dispatch(
            gather,
            &ComputeDispatch {
                groups: [1; 3],
                bindings: &inputs,
            },
        )?;
        frame.dispatch(
            copy,
            &ComputeDispatch {
                groups: [1; 3],
                bindings: &[read(output), write(copied)],
            },
        )?;
        panels.draw(frame, pipe, targets, [0.75, 0., 1., 2.])
    };
    assert_eq!(
        gpu.frame(|frame| {
            frame.write_buffer(indices, 0, ORDER.map(u32::to_ne_bytes).as_flattened())?;
            frame.write_buffer(records, 0, &data)?;
            frame.write_buffer(factor, 0, [1f32.to_ne_bytes(); 4].as_flattened())?;
            record(frame)
        })?,
        Receipt::OffscreenSubmitted
    );
    println!("copy -> gather -> copy + procedural storage draw x2");
    pixels(gpu, target, |x| if x < 4 { RED } else { GREEN })?;
    let mut values = [[0u8; 4]; 32];
    gpu.read_buffer(copied.range(), values.as_flattened_mut())?;
    let values = values.map(f32::from_ne_bytes);
    let expected =
        ORDER.map(|index| COLORS[index as usize].map(|c| c * if index < 3 { 1. } else { 2. }));
    assert_eq!(values, expected.as_flattened());
    let mut tail = [0; 16];
    gpu.read_buffer(
        BufferRange {
            offset: 112,
            bytes: 16,
            ..output.range()
        },
        &mut tail,
    )?;
    assert_eq!(tail, [32f32.to_ne_bytes(); 4].as_flattened());
    println!("gather + GPU copy: {expected:?}, offset 112: [32; 4]");
    for _ in 0..3 {
        let _ = gpu.frame(record)?;
    }
    allocations::check("1000 native compute + compute + draw frames", || {
        for _ in 0..1000 {
            let _ = gpu.frame(record).unwrap();
        }
    });
    clip_planes(gpu, &panels, pipe, targets)?;
    depth(gpu, &panels, target)?;
    gpu.release_custom_pipeline(pipe)?;
    assert!(
        gpu.frame(|frame| panels.draw(frame, pipe, targets, [0., 0., 1., 2.]))
            .is_err()
    );
    gpu.release_compute_pipeline(copy)?;
    assert!(
        gpu.frame(|f| f.dispatch(
            copy,
            &ComputeDispatch {
                groups: [1; 3],
                bindings: &[read(output), write(copied)]
            }
        ))
        .is_err()
    );
    reject_invalid(gpu, gather, indices, inputs)
}

fn reject_invalid(
    gpu: &mut GraphicsDevice<'_>,
    gather: ComputePipelineId,
    indices: GpuBufferId,
    mut inputs: [ComputeBinding<'_>; 4],
) -> Result<(), Error> {
    let before = gpu.stats().submitted;
    let wrong_kind = gpu.gpu_buffer(BufferKind::Vertex, 32)?;
    inputs[0] = read(wrong_kind);
    let wrong_usage = ComputeDispatch {
        groups: [1; 3],
        bindings: &inputs,
    };
    assert!(
        gpu.frame(|f| {
            f.write_buffer(wrong_kind, 0, &[0; 32])?;
            f.dispatch(gather, &wrong_usage)
        })
        .is_err()
    );
    for (offset, bytes, capacity) in [(4, 28, 32), (0, 28, 32), (4, 32, 32), (0, 64, 64)] {
        inputs[0] = bind(
            0,
            Resource::ReadBuffer(BufferRange {
                offset,
                bytes,
                capacity,
                ..indices.range()
            }),
        );
        let bad = ComputeDispatch {
            groups: [1; 3],
            bindings: &inputs,
        };
        assert!(gpu.frame(|frame| frame.dispatch(gather, &bad)).is_err());
    }
    let scalar = storage(gpu, 4)?;
    let one = [0u32, 1, 3, 0].map(u32::to_ne_bytes);
    let first = [
        read(scalar),
        inputs[1],
        inputs[2],
        bind(0, Resource::Uniform(one.as_flattened())),
    ];
    let single = ComputeDispatch {
        groups: [1; 3],
        bindings: &first,
    };
    assert!(gpu.frame(|f| f.dispatch(gather, &single)).is_err());
    assert_eq!(before, gpu.stats().submitted);
    let _ = gpu.frame(|f| {
        f.write_buffer(scalar, 0, &1u32.to_ne_bytes())?;
        f.dispatch(gather, &single)
    })?;
    let mut value = [0; 4];
    gpu.read_buffer(scalar.range(), &mut value)?;
    assert_eq!(u32::from_ne_bytes(value), 1);
    let before = gpu.stats().submitted;
    inputs[0] = read(indices);
    gpu.release_buffer(indices)?;
    let replacement = storage(gpu, 32)?;
    assert_ne!(replacement, indices);
    assert!(
        gpu.frame(|f| f.dispatch(
            gather,
            &ComputeDispatch {
                groups: [1; 3],
                bindings: &inputs
            }
        ))
        .is_err()
    );
    assert_eq!(before, gpu.stats().submitted);
    println!(
        "storage offset, short, overflow, forged capacity and expired buffer/pipelines: rejected"
    );
    Ok(())
}

fn clip_planes(
    gpu: &mut GraphicsDevice<'_>,
    panels: &Panels<'_>,
    pipe: CustomPipelineId<'_>,
    targets: RenderTargets,
) -> Result<(), Error> {
    // With depth testing disabled, clamping instead of clipping would paint
    // both halves. Include the hidden-instance sentinel and the exact planes.
    for z in [-0.25, 0.0, 1.0, 1.25, 2.0] {
        let _ = gpu.frame(|f| panels.draw(f, pipe, targets, [z, 0., 1., 2.]))?;
        pixels(gpu, targets.color, |x| {
            if !(0.0..=1.0).contains(&z) {
                BLACK
            } else if x < 4 {
                RED
            } else {
                GREEN
            }
        })?;
    }
    println!("depth clip: both planes inclusive, out-of-range and z=2 hidden");
    Ok(())
}

fn depth(
    gpu: &mut GraphicsDevice<'_>,
    panels: &Panels<'_>,
    target: GpuTextureId,
) -> Result<(), Error> {
    let ms = TextureDesc {
        samples: SampleCount::Four,
        ..COLOR
    };
    let color = gpu.gpu_texture(ms)?;
    let depth = gpu.gpu_texture(TextureDesc {
        format: TextureFormat::Depth32Float,
        usage: TextureUsage::Depth,
        ..ms
    })?;
    let desc = |depth_write| PipelineDesc {
        samples: ms.samples,
        depth: DepthTest::GreaterEqual { depth_write },
        ..Default::default()
    };
    let opaque = gpu.custom_pipeline(panels.program, desc(true))?;
    let clear = RenderTargets {
        depth: Some((depth, DepthLoad::Clear(0.))),
        resolve: Some(target),
        ..RenderTargets::new(color, CLEAR)
    };
    let load = RenderTargets {
        depth: Some((depth, DepthLoad::Load)),
        load: LoadOp::Load,
        ..clear
    };
    assert!(
        gpu.frame(|f| panels.draw(f, opaque, load, [0.5, 0., 1., 2.]))
            .is_err()
    );
    // With reverse-Z, a clamped negative value would pass GreaterEqual(0).
    for z in [-0.25, 1.25, 2.0] {
        let _ = gpu.frame(|f| panels.draw(f, opaque, clear, [z, 0., 1., 2.]))?;
        pixels(gpu, target, |_| BLACK)?;
    }
    let _ = gpu.frame(|f| {
        panels.draw(f, opaque, clear, [0.75, 0., 1., 2.])?;
        panels.draw(f, opaque, load, [0.25, 2., 1., 2.])
    })?;
    println!("4x MSAA D32 reverse depth: near red/green, far blue rejected");
    let halves = |x| if x < 4 { RED } else { GREEN };
    pixels(gpu, target, halves)?;
    for blend in [Blend::Straight, Blend::Premultiplied] {
        let transparent = gpu.custom_pipeline(
            panels.program,
            PipelineDesc {
                blend,
                ..desc(false)
            },
        )?;
        let overlay = Panels { blend, ..*panels };
        let _ = gpu.frame(|f| overlay.draw(f, transparent, load, [0.9, 2., 1., 2.]))?;
        println!("{blend:?}, depth writes off");
        pixels(gpu, target, |x| {
            if x < 4 {
                [128, 0, 128, 255]
            } else {
                [0, 128, 128, 255]
            }
        })?;
        let _ = gpu.frame(|f| panels.draw(f, opaque, load, [0.75, 0., 1., 2.]))?;
        pixels(gpu, target, halves)?;
    }
    // 3.5 pixels: exactly two of four samples in column three.
    let _ = gpu.frame(|f| panels.draw(f, opaque, clear, [0.5, 0., 0.875, 1.]))?;
    pixels(gpu, target, |x| match x {
        0..3 => RED,
        3 => [128, 0, 0, 255],
        _ => BLACK,
    })
}
