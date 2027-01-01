use crate::{support::*, *};

fn indexed() -> Result<DrawStream<'static>> {
    Ok(DrawStream {
        indices: Some(IndexStream::new(
            &[0, 0, 1, 0, 2, 0],
            0,
            3,
            IndexFormat::U16,
        )?),
        ..DrawStream::procedural(3, 1, Rect::full(SIZE))
    })
}

#[test]
fn anonymous_cancellation_and_rejection_create_no_buffers_without_a_flush() -> Result {
    with_constant(16, |program| {
        let mut d = GraphicsDevice::new(DeviceConfig {
            transfer: TransferLimits {
                baseline: 512,
                max_bytes: 512,
            },
            staging: StagingLimits {
                upload_bytes: 512,
                ..Default::default()
            },
            ..config(ShaderPolicy::ForceWgsl)
        })?;
        let target = image(&mut d, TextureFormat::Rgba8Unorm, TextureUsage::Color)?;
        let targets = RenderTargets::new(target, LoadOp::Clear([0.; 4]));
        let capture = d.reserve_readback(256)?;
        let pipeline = d.custom_pipeline(program, PipelineDesc::default())?;
        let stream = indexed()?;
        let initial = d.gpu.buffer_creations.get();
        for i in 0..96 {
            let mut f = Frame::begin(&mut d)?;
            draw(
                &mut f,
                pipeline,
                program,
                targets,
                [1.; 4],
                Blend::Opaque,
                &[stream],
            )?;
            f.download_region(target, Rect::full(SIZE), capture)?;
            match i % 3 {
                0 => drop(f),
                1 => {
                    assert!(
                        draw(
                            &mut f,
                            pipeline,
                            program,
                            targets,
                            [1.; 4],
                            Blend::Opaque,
                            &[stream]
                        )
                        .is_err()
                    );
                    assert!(f.submit().is_err());
                }
                _ => assert!(matches!(
                    f.submit(),
                    Err(Error::Graphics("physical upload staging capacity exceeded"))
                )),
            }
            assert_eq!(d.gpu.buffer_creations.get(), initial);
            assert_eq!(d.resources.readback_usage.get(), 0);
            assert_eq!(d.stats().submitted, 0);
        }
        d.release_readback(capture)?;
        Ok(())
    })
}

#[test]
fn anonymous_streams_share_one_target_per_retired_flight() -> Result {
    with_constant(16, |program| {
        let mut d = GraphicsDevice::new(config(ShaderPolicy::ForceWgsl))?;
        let target = image(&mut d, TextureFormat::Rgba8Unorm, TextureUsage::Color)?;
        let pipeline = d.custom_pipeline(program, PipelineDesc::default())?;
        let targets = RenderTargets::new(target, LoadOp::Clear([0.; 4]));
        let stream = indexed()?;
        let mut first = stream;
        first.indices = Some(IndexStream::new(&[0; 6], 0, 3, IndexFormat::U16)?);
        let initial = d.gpu.buffer_creations.get();
        for _ in 0..8 {
            let _ = d.frame(|f| {
                draw(
                    f,
                    pipeline,
                    program,
                    targets,
                    [1.; 4],
                    Blend::Opaque,
                    &[first, stream],
                )
            })?;
        }
        // Each flight owns one baseline, one uniform page and one index target.
        assert_eq!(d.gpu.buffer_creations.get() - initial, 6);
        pixels(&mut d, target, |_, _| [255; 4])
    })
}
