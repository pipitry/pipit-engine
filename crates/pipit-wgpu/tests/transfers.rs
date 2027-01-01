use pipit_wgpu::*;
use pshd::{Format, Kind, Shader, Stage};
mod support;
use support::*;

#[test]
fn mipmap_npot_patch_srgb_and_bc7() -> Result {
    let vl = layout(Stage::Vertex, [0; 3], &[]);
    let fl = layout(
        Stage::Fragment,
        [0; 3],
        &[(Kind::Sampler, 0, 0), (Kind::Uniform, 0, 16)],
    );
    let vb = fixture!("triangle", "position", &vl);
    let fb = fixture!("lod", "lod", &fl);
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
            entry: "lod",
            layout: &fl,
        },
    };
    for policy in [ShaderPolicy::ForceWgsl, ShaderPolicy::ForceSpirV] {
        let mut d = GraphicsDevice::new(config(policy))?;
        let target = image(&mut d, TextureFormat::Rgba8Unorm, TextureUsage::Color)?;
        let sampler = d.gpu_sampler(Filter::Linear, AddressMode::ClampToEdge)?;
        let p = d.custom_pipeline(&program, PipelineDesc::default())?;
        assert_eq!(d.custom_format(p)?, policy.formats()[0]);
        for format in [TextureFormat::Rgba8Unorm, TextureFormat::Rgba8UnormSrgb] {
            let desc = TextureDesc {
                size: [7, 5],
                format,
                usage: TextureUsage::Mipmapped,
                samples: SampleCount::One,
            };
            let texture = d.gpu_texture(desc)?;
            let data = [128, 128, 128, 255].repeat(35);
            let _ = d.frame(|f| f.write_texture(texture, &data))?;
            let mut base = vec![0; data.len()];
            d.read_texture(texture, &mut base)?;
            assert_eq!(base, data);
            for level in 0..=2 {
                let uniform = bytes(&[level as f32, 0., 0., 0.]);
                let _ = d.frame(|f| {
                    f.custom_pass(
                        p,
                        RenderTargets::new(target, LoadOp::Clear([0.; 4])),
                        &CustomDrawPass {
                            program: &program,
                            vertex: &[],
                            fragment: &[
                                bind(
                                    0,
                                    Resource::Sampled {
                                        texture: texture.key(),
                                        sampler: sampler.key(),
                                    },
                                ),
                                bind(0, Resource::Uniform(&uniform)),
                            ],
                            blend: Blend::Opaque,
                            size: SIZE,
                            draws: &[DrawStream::procedural(3, 1, Rect::full(SIZE))],
                        },
                    )
                })?;
                let value = if format == TextureFormat::Rgba8Unorm {
                    128
                } else {
                    55
                };
                pixels(&mut d, target, |_, _| [value, value, value, 255])?;
            }
            let _ = d.frame(|f| {
                f.patch_texture(texture, Rect::full(desc.size), &[255, 0, 0, 255].repeat(35))
            })?;
            let uniform = bytes(&[2., 0., 0., 0.]);
            let draw = |f: &mut Frame<'_, '_>| {
                f.custom_pass(
                    p,
                    RenderTargets::new(target, LoadOp::Clear([0.; 4])),
                    &CustomDrawPass {
                        program: &program,
                        vertex: &[],
                        fragment: &[
                            bind(
                                0,
                                Resource::Sampled {
                                    texture: texture.key(),
                                    sampler: sampler.key(),
                                },
                            ),
                            bind(0, Resource::Uniform(&uniform)),
                        ],
                        blend: Blend::Opaque,
                        size: SIZE,
                        draws: &[DrawStream::procedural(3, 1, Rect::full(SIZE))],
                    },
                )
            };
            let _ = d.frame(draw)?;
            pixels(&mut d, target, |_, _| [255, 0, 0, 255])?;
            assert!(
                d.frame(|f| {
                    f.patch_texture(texture, Rect::full(desc.size), &[0, 255, 0, 255].repeat(35))?;
                    Err(Error::InvalidDispatch)
                })
                .is_err()
            );
            let _ = d.frame(draw)?;
            pixels(&mut d, target, |_, _| [255, 0, 0, 255])?;
            println!("{policy:?} {format:?} 7x5 mip levels 0..2, rebuild, rollback PASS");
        }
        compressed(&mut d, &program, p, target, sampler, policy)?;
    }
    Ok(())
}
fn compressed(
    d: &mut GraphicsDevice,
    program: &Program<'_>,
    p: CustomPipelineId<'_>,
    target: GpuTextureId,
    sampler: GpuSamplerId,
    policy: ShaderPolicy,
) -> Result {
    for format in [TextureFormat::Bc7Unorm, TextureFormat::Astc4x4Unorm] {
        let desc = TextureDesc {
            size: [4, 4],
            format,
            usage: TextureUsage::Sampled,
            samples: SampleCount::One,
        };
        assert!(!d.supports_texture(TextureDesc {
            size: [37, 29],
            ..desc
        }));
        assert!(
            d.gpu_texture(TextureDesc {
                size: [37, 29],
                ..desc
            })
            .is_err()
        );
        if !d.supports_texture(desc) {
            println!("{format:?} unavailable on adapter");
            continue;
        }
        let texture = d.gpu_texture(desc)?;
        // BC7 mode 6 with zero endpoints encodes opaque black. ASTC uses a void-extent constant block.
        let block = if format == TextureFormat::Bc7Unorm {
            [0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        } else {
            [
                0xfc, 0xfd, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0xff, 0xff,
            ]
        };
        let _ = d.frame(|f| f.write_texture(texture, &block))?;
        let mut read = [0; 16];
        d.read_texture(texture, &mut read)?;
        assert_eq!(read, block);
        let uniform = bytes(&[0.; 4]);
        let _ = d.frame(|f| {
            f.custom_pass(
                p,
                RenderTargets::new(target, LoadOp::Clear([1.; 4])),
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
                        bind(0, Resource::Uniform(&uniform)),
                    ],
                    blend: Blend::Opaque,
                    size: SIZE,
                    draws: &[DrawStream::procedural(3, 1, Rect::full(SIZE))],
                },
            )
        })?;
        pixels(d, target, |_, _| {
            if format == TextureFormat::Bc7Unorm {
                [0; 4]
            } else {
                [0, 0, 0, 255]
            }
        })?;
        println!("{policy:?} {format:?} 4x4 upload/sample/readback, 37x29 rejection PASS");
    }
    Ok(())
}
#[test]
fn reserved_capture_exceeds_logical_budget_but_sync_read_cannot() -> Result {
    let mut d = GraphicsDevice::new(DeviceConfig {
        transfer: TransferLimits {
            baseline: 512,
            max_bytes: 512,
        },
        ..Default::default()
    })?;
    let image = d.gpu_texture(TextureDesc {
        size: [32, 16],
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::Color,
        samples: SampleCount::One,
    })?;
    let slot = d.reserve_readback(2048)?;
    let buffer = d.gpu_buffer(BufferKind::Storage, 512)?;
    let other = d.reserve_readback(512)?;
    let _ = d.frame(|f| {
        f.write_buffer(buffer, 0, &[7; 512])?;
        f.download_buffer(buffer.range(), other)?;
        f.attachment_pass(RenderTargets::new(image, LoadOp::Clear([1., 0., 0., 1.])))?;
        f.download_region(image, Rect::full([32, 16]), slot)
    })?;
    let mut pixels = [0; 2048];
    d.map_readback_wait(slot, &mut pixels)?;
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [255, 0, 0, 255])
    );
    let mut result = [0; 512];
    d.map_readback_wait(other, &mut result)?;
    assert_eq!(result, [7; 512]);
    d.release_readback(slot)?;
    d.release_readback(other)?;
    assert!(d.read_texture(image, &mut pixels).is_err());
    assert!(d.frame(|f| f.write_texture(image, &[1; 2048])).is_err());
    assert_eq!(d.stats().downloads, 2);
    Ok(())
}

#[test]
fn readback_states_cancellation_and_rejections() -> Result {
    for policy in [ShaderPolicy::ForceWgsl, ShaderPolicy::ForceSpirV] {
        let mut d = GraphicsDevice::new(config(policy))?;
        let image = image(&mut d, TextureFormat::R8Unorm, TextureUsage::Color)?;
        let _ = d.frame(|f| {
            f.attachment_pass(RenderTargets::new(image, LoadOp::Clear([0.5, 0., 0., 1.])))
        })?;
        let slot = d.reserve_readback(64)?;
        let mut read = [0; 64];
        assert!(d.map_readback(slot, &mut read).is_err());
        assert!(
            d.frame(|f| {
                f.download_region(image, Rect::full(SIZE), slot)?;
                Err(Error::InvalidDispatch)
            })
            .is_err()
        );
        assert!(d.map_readback(slot, &mut read).is_err());
        let _ = d.frame(|f| f.download_region(image, Rect::full(SIZE), slot))?;
        assert!(
            d.frame(|f| f.download_region(image, Rect::full(SIZE), slot))
                .is_err()
        );
        assert!(d.map_readback(slot, &mut [0; 63]).is_err());
        let maps = d.stats().download_maps;
        let mut ready = d.map_readback(slot, &mut read)?;
        for _ in 0..100 {
            if ready {
                break;
            }
            ready = d.map_readback(slot, &mut read)?;
        }
        if !ready {
            d.map_readback_wait(slot, &mut read)?;
        }
        assert!(read.iter().all(|v| *v == 128));
        assert_eq!(d.stats().download_maps - maps, 1);
        assert!(d.map_readback(slot, &mut read)?);
        assert_eq!(d.stats().download_maps - maps, 1);
        d.release_readback(slot)?;
        assert!(d.map_readback(slot, &mut read).is_err());
        let cancelled = d.reserve_readback(64)?;
        let _ = d.frame(|f| f.download_region(image, Rect::full(SIZE), cancelled))?;
        let maps = d.stats().download_maps;
        d.release_readback(cancelled)?;
        d.completed(true)?;
        assert_eq!(d.stats().download_maps, maps);
        let wrong = d.reserve_readback(63)?;
        assert!(
            d.frame(|f| f.download_region(image, Rect::full(SIZE), wrong))
                .is_err()
        );
        d.release_readback(wrong)?;
        let other = GraphicsDevice::new(config(policy))?;
        assert!(d.identity().check(&other).is_err());
        let mut other = other;
        assert!(other.read_texture(image, &mut read).is_err());
        assert!(
            d.gpu_texture(TextureDesc {
                size: [32768, 1],
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsage::Color,
                samples: SampleCount::One
            })
            .is_err()
        );
        assert!(
            d.gpu_texture(TextureDesc {
                size: [8, 8],
                format: TextureFormat::R8Unorm,
                usage: TextureUsage::Sampled,
                samples: SampleCount::Four
            })
            .is_err()
        );
        println!(
            "{policy:?} R8 clear, Reserved/Recorded/Submitted/Mapping/Ready, rollback, cancel without map, cross-device errors PASS"
        );
    }
    Ok(())
}
#[test]
fn auto_rejects_invalid_wgsl_and_abi_without_fallback() -> Result {
    let abi = layout(Stage::Compute, [1; 3], &[(Kind::WriteBuffer, 0, 4)]);
    let valid = fixture!("initialize", "initialize", &abi);
    let valid = Shader::from_bytes(&valid)?;
    let spv = valid.select("initialize", &abi, &[Format::SpirV])?;
    let invalid = package_with(
        "initialize",
        &abi,
        &[(Format::SpirV, spv.code), (Format::Wgsl, b"invalid wgsl")],
    );
    let kernel = ComputeKernel::parse(&invalid, "initialize", &abi)?;
    let mut auto = GraphicsDevice::new(DeviceConfig::default())?;
    assert!(auto.compute_pipeline(&kernel, &[]).is_err());
    let mut spirv = GraphicsDevice::new(config(ShaderPolicy::ForceSpirV))?;
    let p = spirv.compute_pipeline(&kernel, &[])?;
    assert_eq!(spirv.compute_format(p)?, Format::SpirV);
    let valid_wgsl = valid.select("initialize", &abi, &[Format::Wgsl])?;
    let text = std::str::from_utf8(valid_wgsl.code)?.replace("@binding(0)", "@binding(7)");
    let invalid = package_with("initialize", &abi, &[(Format::Wgsl, text.as_bytes())]);
    let kernel = ComputeKernel::parse(&invalid, "initialize", &abi)?;
    assert!(auto.compute_pipeline(&kernel, &[]).is_err());
    Ok(())
}
