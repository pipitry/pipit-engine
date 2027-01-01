use super::*;
use w::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};

// An offscreen attachment makes all swapchain encodings readable without
// requiring COPY_SRC from the user's surface or opening a window in libtest.
#[test]
fn sdr_blit_preserves_display_bytes_alpha_and_orientation() -> Result<(), Error> {
    let mut d = GraphicsDevice::new(Default::default())?;
    let img = d.gpu_texture(TextureDesc {
        size: [2, 2],
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::Color,
        samples: SampleCount::One,
    })?;
    let colors: [[u8; 4]; 4] = [
        [10, 24, 128, 33],
        [0, 255, 64, 87],
        [127, 255, 81, 128],
        [255, 0, 1, 255],
    ];
    let _ = d.frame(|f| f.write_texture(img, colors.as_flattened()))?;
    let source = &d.resources.images.get(img.key())?.handle.view;
    let gpu = &d.gpu;
    for format in [Rgba8Unorm, Bgra8Unorm, Rgba8UnormSrgb, Bgra8UnormSrgb] {
        let blit = blit::Blit::new(gpu, format)?;
        let group = blit.bind(gpu, source)?;
        let size = capabilities::extent(2, 2);
        let attachment = gpu.device.create_texture(&w::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format,
            usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let command = blit.encode(gpu, &group, &attachment)?;
        let buffer = gpu.buffer(
            512,
            w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            false,
        )?;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            attachment.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(2),
                },
            },
            size,
        );
        assert!(gpu.queue.submit([command, encoder.finish()]).is_some());
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(w::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        gpu.poll(w::PollType::wait_indefinitely())?;
        rx.recv().unwrap().unwrap();
        let bytes = buffer.get_mapped_range(..).unwrap();
        for (i, mut expected) in colors.into_iter().enumerate() {
            if matches!(format, Bgra8Unorm | Bgra8UnormSrgb) {
                expected.swap(0, 2);
            }
            let start = i / 2 * 256 + i % 2 * 4;
            let pixel = &bytes[start..start + 4];
            assert!(
                pixel.iter().zip(expected).all(|(&v, e)| v.abs_diff(e) <= 1),
                "{format:?} {pixel:?} != {expected:?}"
            );
            assert_eq!(pixel[3], expected[3]);
        }
    }
    Ok(())
}

#[test]
fn acquire_error_commits_upload_and_capture_but_record_error_never_acquires() -> Result<(), Error> {
    let mut d = GraphicsDevice::new(Default::default())?;
    let img = d.gpu_texture(TextureDesc {
        size: [1, 1],
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsage::Color,
        samples: SampleCount::One,
    })?;
    let mut bad = Frame::begin(&mut d)?;
    assert!(bad.write_texture(img, &[42]).is_err());
    assert!(bad.submit_with(|_| panic!("premature acquire")).is_err());
    assert_eq!(d.stats().submitted, 0);
    let download = d.reserve_readback(4)?;
    let mut frame = Frame::begin(&mut d)?;
    frame.write_texture(img, &[10, 20, 30, 40])?;
    frame.download_region(img, Rect::full([1, 1]), download)?;
    let (receipt, result) = frame.submit_with(|_| Err(driver("acquire", "injected")))?;
    assert_eq!(receipt, Receipt::OffscreenSubmitted);
    assert!(matches!(result, Err(Error::Driver { .. })));
    let mut pixel = [0; 4];
    d.map_readback_wait(download, &mut pixel)?;
    assert_eq!(pixel, [10, 20, 30, 40]);
    assert_eq!(d.stats().submitted, 1);
    assert_eq!(d.stats().uploads, 1);
    assert_eq!(d.stats().downloads, 1);
    Ok(())
}
