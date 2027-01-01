use pipit_wgpu::*;
mod support;
#[test]
fn metal_transfers_and_transactions() -> Result<(), Box<dyn std::error::Error>> {
    for policy in [ShaderPolicy::ForceWgsl, ShaderPolicy::ForceSpirV] {
        let mut d = GraphicsDevice::new(DeviceConfig {
            shader_policy: policy,
            ..Default::default()
        })?;
        let info = d.adapter_info();
        println!("driver {} adapter {info:?}", d.driver());
        if std::env::var_os("PIPIT_REQUIRE_LAVAPIPE").is_some() {
            assert_eq!(d.driver(), "vulkan");
            assert!(
                info.name.to_ascii_lowercase().contains("llvmpipe")
                    && info.driver.eq_ignore_ascii_case("llvmpipe"),
                "expected Mesa Lavapipe, got {info:?}"
            );
        }
        let desc = TextureDesc {
            size: [37, 29],
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsage::Color,
            samples: SampleCount::One,
        };
        let image = d.gpu_texture(desc)?;
        let target = RenderTargets::new(image, LoadOp::Clear([1., 0., 0., 1.]));
        let _ = d.frame(|f| f.attachment_pass(target))?;
        let mut bytes = vec![0; 37 * 29 * 4];
        d.read_texture(image, &mut bytes)?;
        assert!(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [255, 0, 0, 255])
        );
        let b = d.gpu_buffer(BufferKind::Index16, 6)?;
        let _ = d.frame(|f| f.write_buffer(b, 0, &[0, 0, 1, 0, 2, 0]))?;
        let mut read = [0; 6];
        d.read_buffer(b.range(), &mut read)?;
        assert_eq!(read, [0, 0, 1, 0, 2, 0]);
        assert!(
            d.frame(|f| {
                f.write_buffer(b, 0, &[2, 0, 1, 0, 0, 0])?;
                Err(Error::InvalidDispatch)
            })
            .is_err()
        );
        d.read_buffer(b.range(), &mut read)?;
        assert_eq!(read, [0, 0, 1, 0, 2, 0]);
        let mut tail = [0; 3];
        d.read_buffer(
            BufferRange {
                offset: 1,
                bytes: 3,
                ..b.range()
            },
            &mut tail,
        )?;
        assert_eq!(tail, [0, 1, 0]);
        let layout = pshd::Layout::new(
            pshd::Stage::Compute,
            [8, 1, 1],
            [pshd::Kind::ReadBuffer, pshd::Kind::WriteBuffer]
                .map(|kind| pshd::Binding {
                    kind,
                    slot: 0,
                    bytes: 16,
                })
                .to_vec(),
        )?;
        let copy = support::fixture!("copy", "copyValues", &layout);
        let kernel = Kernel::parse(&copy, "copyValues", &layout)?;
        let mut ring = Offscreen::with_config(
            &kernel,
            2,
            8,
            DeviceConfig {
                shader_policy: policy,
                transfer: TransferLimits {
                    baseline: 512,
                    max_bytes: 512,
                },
                ..Default::default()
            },
        )?;
        assert_eq!(ring.format(), policy.formats()[0]);
        assert_eq!(ring.submit(&[])?, Receipt::Idle);
        let _ = ring.submit(&[[3.; 4]; 8])?;
        let _ = ring.submit(&[[7.; 4]; 8])?;
        assert!(matches!(ring.submit(&[[4.; 4]; 8]), Err(Error::Full)));
        assert_eq!(ring.wait_read()?, Some(vec![[3.; 4]; 8]));
        assert_eq!(ring.wait_read()?, Some(vec![[7.; 4]; 8]));
    }
    Ok(())
}
