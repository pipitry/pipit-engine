#![forbid(unsafe_code)]
use pipit_2d::native::{resources::*, *};

fn desc(format: TextureFormat) -> TextureDescriptor {
    TextureDescriptor {
        size: [37, 29],
        format,
        filter: SamplerFilter::Linear,
        address_mode: AddressMode::Repeat,
        retention: PixelRetention::KeepCpuReadable,
    }
}

#[test]
fn byte_counts_and_block_patches_include_partial_edges() {
    use TextureFormat::*;
    let mut textures = TextureRegistry::default();
    for (format, bytes) in [
        (R8Unorm, 1073),
        (Rgba8Unorm, 4292),
        (Rgba8UnormSrgb, 4292),
        (Bc7Unorm, 1280),
        (Bc7UnormSrgb, 1280),
        (Astc4x4Unorm, 1280),
        (Astc4x4UnormSrgb, 1280),
    ] {
        let d = desc(format);
        assert_eq!(format.byte_len(d.size), Some(bytes));
        for size in [[0, 1], [1, 16385], [u32::MAX; 2]] {
            assert_eq!(format.byte_len(size), None);
        }
        for bad in [bytes - 1, bytes + 1] {
            assert_eq!(
                textures.create(d, vec![0; bad]),
                Err(ResourceError::InvalidLength)
            );
        }
        let id = textures.create_sampled(d, vec![0; bytes], false).unwrap();
        let ticket = textures.begin_upload(id, 1).unwrap();
        textures.finish_upload(ticket).unwrap();
        assert!(!textures.get(id).unwrap().hardware_decode());
        assert_eq!(textures.get(id).unwrap().descriptor().format, format);
        if format.block().0 == 1 {
            continue;
        }
        let corner = Rect {
            x: 36,
            y: 28,
            width: 1,
            height: 1,
        };
        for invalid in [
            Rect { x: 35, ..corner },
            Rect { x: 32, ..corner },
            Rect { y: 24, ..corner },
        ] {
            assert_eq!(
                textures.update_rect(id, invalid, &[7; 16]),
                Err(ResourceError::InvalidRegion)
            );
        }
        assert_eq!(
            textures.update_rect(id, corner, &[7; 4]),
            Err(ResourceError::InvalidLength)
        );
        assert_eq!(textures.get(id).unwrap().dirty_rect(), None);
        textures.update_rect(id, corner, &[9; 16]).unwrap();
        let data = textures.get(id).unwrap().pixels().unwrap();
        assert_eq!(data[..1264], [0; 1264]);
        assert_eq!(data[1264..], [9; 16]);
        assert_eq!(
            textures.create_with_fallback(d, vec![0; 1280], false, || vec![0; 4291]),
            Err(ResourceError::InvalidLength)
        );
        let rgba = textures
            .create_with_fallback(d, vec![0; 1280], false, || vec![0; 4292])
            .unwrap();
        assert_eq!(
            textures.get(rgba).unwrap().descriptor().format,
            Rgba8Unorm.sampling_format(format.srgb())
        );
    }
}

#[test]
fn projections_validate_and_reverse_depth() {
    let size = [1280, 720];
    let rect = Rect::full(size);
    let camera = Camera2d::new(size, rect, rect.into(), [1., 2.], 1., LoadOp::Load).unwrap();
    assert_eq!(Projection::Ortho.matrix(&camera), Some(camera.projection()));
    let matrix = |fov, n, f| CameraKey::perspective(fov, n, f).projection.matrix(&camera);
    for args in [
        [0., 1., 2.],
        [3.2, 1., 2.],
        [1., 1., 1.],
        [1., 0., 1.],
        [1., 1., f32::INFINITY],
        [f32::NAN, 1., 2.],
    ] {
        assert_eq!(matrix(args[0], args[1], args[2]), None);
    }
    let m = matrix(std::f32::consts::FRAC_PI_2, 1., 100.).unwrap();
    let z = |d: f32| (m[3][2] - m[2][2] * d) / d;
    assert!((z(1.) - 1.).abs() < 1e-6 && z(100.).abs() < 1e-6 && z(3.) > z(4.));
    assert_eq!(m[3][0], -m[0][0]);
    assert_eq!(m[3][1], -2. * m[1][1]);
}

#[test]
fn uniform_lanes_align_without_changing_payload_lengths() {
    let mut arena = UniformArena::with_capacity(160);
    let a = arena.push_bytes(&[1; 3]);
    let b = arena.push(&[[7u32; 4]; 7]);
    let c = arena.push(&[[9.0f32; 4]; 2]);
    for (handle, n) in [(a, 3), (b, 112), (c, 32)] {
        let bytes = arena.get(handle).unwrap();
        assert_eq!(bytes.len(), n);
        assert_eq!(bytes.as_ptr().align_offset(16), 0);
    }
    assert_eq!(arena.get(b).unwrap(), bytemuck::bytes_of(&[[7u32; 4]; 7]));
    arena.clear();
    assert!(arena.get(a).is_none());
}

#[test]
fn capture_types_are_not_interchangeable_and_cancel_is_terminal() {
    let mut q = CaptureQueue::default();
    let req = CaptureRequest {
        camera: 1,
        generation: 10,
        size: [5, 3],
    };
    let crop = Rect {
        x: 1,
        y: 1,
        width: 3,
        height: 2,
    };
    assert_eq!(
        q.region(req, Rect { x: 3, ..crop }),
        Err(ResourceError::InvalidRegion)
    );
    assert_eq!(
        q.buffer(BufferId(1), u32::MAX, 1),
        Err(ResourceError::InvalidRegion)
    );
    let a = q.region(req, crop).unwrap();
    let b = q.buffer(BufferId(1), 1, 3).unwrap();
    let c = q.enqueue(req).unwrap();
    q.submit(a).unwrap();
    q.submit(b).unwrap();
    q.cancel(c).unwrap();
    assert_eq!(q.front(), None);
    let image = || CapturedFrame {
        generation: 10,
        size: [3, 2],
        rgba8: vec![0; 24],
    };
    assert_eq!(q.complete(b, image()), Err(ResourceError::MismatchedFrame));
    assert_eq!(
        q.complete_buffer(b, vec![1, 2]),
        Err(ResourceError::InvalidLength)
    );
    q.complete_buffer(b, vec![1, 2, 3]).unwrap();
    q.complete(a, image()).unwrap();
    assert_eq!(q.remove(a), Some(CaptureState::Ready(image())));
    assert_eq!(q.remove(b), Some(CaptureState::BufferReady(vec![1, 2, 3])));
    assert_eq!(
        q.complete(c, image()),
        Err(ResourceError::InvalidTransition)
    );
    assert_eq!(q.remove(c), Some(CaptureState::Cancelled));
}
