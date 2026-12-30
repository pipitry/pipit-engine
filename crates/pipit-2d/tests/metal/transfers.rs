use super::*;
use pipit_sdl::ComputeKernel;

// Only this downstream host decodes PNGs; the scene crate consumes raw pixels.
pub fn png() {
    let png = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4,
        0, 0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5,
        1, 1, 39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
    let mut textures = TextureRegistry::new();
    let desc = TextureDescriptor {
        size: [decoded.width(), decoded.height()],
        format: TextureFormat::Rgba8UnormSrgb,
        filter: SamplerFilter::default(),
        address_mode: AddressMode::ClampToEdge,
        retention: PixelRetention::KeepCpuReadable,
    };
    let id = textures.create(desc, decoded.into_raw()).unwrap();
    let tex = textures.get(id).unwrap();
    assert_eq!(tex.pixels().unwrap(), [0, 0, 0, 255]);
    let camera = |size| view(0, size, CameraKey::WINDOW).camera;
    let first = camera(tex.descriptor().size);
    assert_eq!(first.area().size, [1., 1.]);
    let resized = camera([80, 40]);
    assert_eq!(resized.area().size, [80., 40.]);
    assert_ne!(first.projection(), resized.projection());
}

pub fn r8(gpu: &mut g::GraphicsDevice<'_>) -> Result<(), Error> {
    let src = gpu.gpu_texture(g::TextureDesc {
        size: [3, 2],
        format: g::TextureFormat::R8Unorm,
        usage: g::TextureUsage::Sampled,
        samples: g::SampleCount::One,
    })?;
    let _ = gpu.frame(|f| f.write_texture(src, &[8, 7, 6, 5, 4, 3]))?;
    let mut out = [0; 6];
    assert!(gpu.read_texture(src, &mut out[..5]).is_err());
    gpu.read_texture(src, &mut out)?;
    assert_eq!(out, [8, 7, 6, 5, 4, 3]);
    gpu.release_texture(src)
}

fn copy<'a>(bindings: &'a [Binding<'a>]) -> FrameCommand<'a> {
    Compute {
        kernel: 2,
        groups: [1; 3],
        bindings,
    }
}

fn read(
    s: &mut Session<'_, '_, '_>,
    commands: &[FrameCommand<'_>],
    id: CaptureId,
) -> Result<Vec<u8>, Error> {
    let mut r = s.submit(commands, None)?;
    assert!(r.submitted && !r.view_submitted && !r.presented && r.camera_id.is_none());
    s.poll(&mut r, true)?;
    assert_eq!(r.completed_captures, 1);
    let Some(CaptureState::BufferReady(data)) = s.captures.remove(id) else {
        panic!("buffer capture")
    };
    Ok(data)
}

pub fn ordered(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let slot = |kind| pshd::Binding {
        kind,
        slot: 0,
        bytes: 16,
    };
    for (key, name) in [(0, "initialize"), (1, "increment"), (2, "copyValue")] {
        let bytes = std::fs::read(format!("{name}.pshd")).unwrap();
        let mut bindings = vec![slot(Kind::WriteBuffer)];
        if key == 2 {
            bindings.insert(0, slot(Kind::ReadBuffer));
        }
        let layout = Layout::new(Stage::Compute, [1; 3], bindings).unwrap();
        let kernel = ComputeKernel::parse(&bytes, name, &layout)?;
        s.kernel(key, &kernel)?;
        assert!(s.kernel(key, &kernel).is_err());
    }
    assert!(!s.submit(&[], None)?.submitted);
    let mut buffer = || s.buffer(g::BufferKind::Storage, 16);
    let (src, a, b) = (buffer()?, buffer()?, buffer()?);
    let mut data = [0; 16];
    data[..3].copy_from_slice(&[1, 2, 3]);
    data[4..].copy_from_slice(&[4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    let upload = UploadBuffer {
        id: src,
        offset: 0,
        data: &data,
    };
    let r = s.submit(&[upload], None)?;
    assert!(r.submitted && !r.view_submitted && r.uploaded_buffers == 1);
    for (offset, len) in [(1, 3), (3, 2), (7, 9), (15, 1)] {
        let id = s.captures.buffer(src, offset, len).unwrap();
        assert_eq!(
            read(s, &[Capture(id)], id)?,
            data[offset as usize..(offset + len) as usize]
        );
    }
    let invalid = s.captures.buffer(src, 15, 2).unwrap();
    assert!(!s.submit(&[Capture(invalid)], None)?.submitted);
    assert!(matches!(
        s.captures.remove(invalid),
        Some(CaptureState::Failed(_))
    ));
    let output = [Binding::WriteStorage(0, src)];
    let op = |kernel| Compute {
        kernel,
        groups: [1; 3],
        bindings: &output,
    };
    let (init, add) = (op(0), op(1));
    let pair = |out| [Binding::Storage(0, src), Binding::WriteStorage(0, out)];
    let (left, right) = (pair(a), pair(b));
    assert!(s.submit(&[copy(&[])], None).is_err());
    assert!(s.submit(&[copy(&left[..1])], None).is_err());
    assert!(s.submit(&[copy(&left[1..])], None).is_err());
    let id = s.captures.buffer(a, 0, 4).unwrap();
    assert_eq!(
        read(
            s,
            &[init, add, init, add, add, copy(&left), Capture(id)],
            id
        )?,
        44u32.to_ne_bytes()
    );
    data[..4].copy_from_slice(&5u32.to_ne_bytes());
    let id = s.captures.buffer(b, 0, 4).unwrap();
    let reset = UploadBuffer {
        id: src,
        offset: 0,
        data: &data,
    };
    assert_eq!(
        read(s, &[reset, add, copy(&right), Capture(id)], id)?,
        7u32.to_ne_bytes()
    );
    let id = s.captures.buffer(a, 0, 4).unwrap();
    assert_eq!(read(s, &[Capture(id)], id)?, 44u32.to_ne_bytes());
    s.release_buffer(a)?;
    assert!(s.submit(&[copy(&left)], None).is_err());
    assert!(s.submit(&[copy(&right)], None)?.submitted);
    s.release_buffer(src)?;
    assert!(s.submit(&[copy(&right)], None).is_err());
    s.release_buffer(b)?;
    assert!(!s.submit(&[], None)?.submitted);
    println!("Metal R8, camera-free transfer, ordered kernels 44/7 and stale input/output passed");
    Ok(())
}
