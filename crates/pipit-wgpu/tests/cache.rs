use pipit_wgpu::*;
use pshd::{Kind, Stage};
mod support;
use support::*;
fn prime_page(
    d: &mut GraphicsDevice,
    target: GpuTextureId,
    size: u32,
    extra: Option<GpuBufferId>,
) -> Result {
    with_constant(size, |program| {
        let p = d.custom_pipeline(program, PipelineDesc::default())?;
        let result = d.frame(|f| {
            if let Some(business) = extra {
                f.write_buffer(business, 0, &[42; 512])?;
            }
            f.custom_pass(
                p,
                RenderTargets::new(target, LoadOp::Clear([0.; 4])),
                &CustomDrawPass {
                    program,
                    vertex: &[],
                    fragment: &[bind(0, Resource::Uniform(&vec![0; size as usize]))],
                    blend: Blend::Opaque,
                    size: SIZE,
                    draws: &[DrawStream::procedural(3, 1, Rect::full(SIZE))],
                },
            )
        });
        if extra.is_some() {
            assert!(matches!(
                result,
                Err(Error::Graphics("physical upload staging capacity exceeded"))
            ));
            return Ok(());
        }
        let _ = result?;
        // Advance the other flight so the next operation reuses this page.
        let _ = d.frame(|f| f.attachment_pass(RenderTargets::new(target, LoadOp::Load)))?;
        d.completed(true)?;
        Ok(())
    })
}

#[test]
fn uniform_cost_is_identical_cold_after_growth_and_after_rejection() -> Result {
    // Include a single logical page with aligned holes as well as two tiny pages.
    for (page_bytes, warm, retry) in [
        (16, false, false),
        (16, true, false),
        (16, true, true),
        (512, false, false),
    ] {
        let mut d = GraphicsDevice::new(DeviceConfig {
            transfer: TransferLimits {
                baseline: 512,
                max_bytes: 512,
            },
            staging: StagingLimits {
                upload_bytes: 544,
                ..Default::default()
            },
            uniform: UniformLimits {
                page_bytes,
                max_pages: 2,
            },
            ..config(ShaderPolicy::ForceWgsl)
        })?;
        let target = image(&mut d, TextureFormat::Rgba8Unorm, TextureUsage::Color)?;
        let business = d.gpu_buffer(BufferKind::Storage, 512)?;
        if warm {
            prime_page(&mut d, target, 16, None)?;
            prime_page(&mut d, target, 512, None)?;
            assert_eq!(d.metrics().uniform_pages, 2);
        }
        with_constant(16, |program| {
            let p = d.custom_pipeline(program, PipelineDesc::default())?;
            let run = |d: &mut GraphicsDevice, count| {
                d.frame(|f| {
                    f.write_buffer(business, 0, &[42; 512])?;
                    for i in 0..count {
                        let mut stream = DrawStream::procedural(3, 1, Rect::full(SIZE));
                        stream.scissor.width = 4;
                        stream.scissor.x = (i % 2) * 4;
                        let (load, color) = if i == 0 {
                            (LoadOp::Clear([0.; 4]), [1., 0., 0., 1.])
                        } else {
                            (LoadOp::Load, [0., 1., 0., 1.])
                        };
                        draw(
                            f,
                            p,
                            program,
                            RenderTargets::new(target, load),
                            color,
                            Blend::Opaque,
                            &[stream],
                        )?;
                    }
                    Ok(())
                })
            };
            let before = d.stats();
            if retry {
                prime_page(&mut d, target, 512, Some(business))?;
                assert!(matches!(
                    run(&mut d, 3),
                    Err(Error::Graphics("uniform arena exhausted"))
                ));
                assert_eq!(d.stats().submitted, before.submitted);
            }
            assert_eq!(run(&mut d, 2)?, Receipt::OffscreenSubmitted);
            assert_eq!(
                d.stats().transient_sets - before.transient_sets,
                if page_bytes == 16 { 2 } else { 1 }
            );
            pixels(&mut d, target, |x, _| {
                if x < 4 {
                    [255, 0, 0, 255]
                } else {
                    [0, 255, 0, 255]
                }
            })
        })?;
    }
    Ok(())
}
#[test]
fn bounded_caches_and_flight_reuse() -> Result {
    let abi = layout(
        Stage::Compute,
        [1; 3],
        &[(Kind::ReadBuffer, 0, 4), (Kind::WriteBuffer, 0, 4)],
    );
    let code = fixture!("copyValue", "copyValue", &abi);
    let k = ComputeKernel::parse(&code, "copyValue", &abi)?;
    let mut d = GraphicsDevice::new(DeviceConfig {
        transfer: TransferLimits {
            baseline: 1024,
            max_bytes: 4096,
        },
        ..config(ShaderPolicy::ForceWgsl)
    })?;
    let p = d.compute_pipeline(&k, &[])?;
    let other = d.compute_pipeline(&k, &[])?;
    assert_eq!(d.metrics().pipeline_hits, 1);
    d.release_compute_pipeline(other)?;
    let a = d.gpu_buffer(BufferKind::Storage, 4)?;
    let b = d.gpu_buffer(BufferKind::Storage, 4)?;
    let dispatch = ComputeDispatch {
        groups: [1; 3],
        bindings: &[
            bind(0, Resource::ReadBuffer(a.range())),
            bind(0, Resource::WriteBuffer(b.range())),
        ],
    };
    for i in 0..8u32 {
        let _ = d.frame(|f| {
            f.write_buffer(a, 0, &i.to_ne_bytes())?;
            f.dispatch(p, &dispatch)
        })?;
    }
    d.completed(true)?;
    assert!(d.metrics().bind_group_hits >= 6);
    assert!(d.stats().allocated_sets <= 2);
    assert!(d.stats().reused_sets >= 6);
    let mut value = [0; 4];
    d.read_buffer(b.range(), &mut value)?;
    assert_eq!(u32::from_ne_bytes(value), 7);
    d.release_buffer(a)?;
    let a2 = d.gpu_buffer(BufferKind::Storage, 4)?;
    assert_ne!(a2, a);
    assert!(d.frame(|f| f.dispatch(p, &dispatch)).is_err());
    let big = d.gpu_buffer(BufferKind::Vertex, 2048)?;
    for _ in 0..4 {
        let _ = d.frame(|f| f.write_buffer(big, 0, &[1; 2048]))?;
    }
    d.completed(true)?;
    assert!(d.stats().transient_sets >= 4);
    assert_eq!(d.stats().transient_sets, d.stats().released_transient_sets);
    let before = d.stats().submitted;
    let cancelled = d.reserve_readback(2048)?;
    assert!(
        d.frame(|f| {
            f.write_buffer(big, 0, &[2; 2048])?;
            f.download_buffer(big.range(), cancelled)?;
            f.write_buffer(big, 0, &[3; 2048])?;
            f.write_buffer(big, 0, &[4; 2048])
        })
        .is_err()
    );
    assert_eq!(d.stats().submitted, before);
    d.release_readback(cancelled)?;
    let mut result = [0; 2048];
    d.read_buffer(big.range(), &mut result)?;
    assert_eq!(result, [1; 2048]);
    Ok(())
}
