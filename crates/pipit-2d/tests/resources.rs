#![forbid(unsafe_code)]
use pipit_2d::native::{
    Rect,
    resources::{PixelRetention::*, ResourceError::*, *},
};

fn descriptor(retention: PixelRetention) -> TextureDescriptor {
    TextureDescriptor {
        size: [3, 2],
        format: TextureFormat::R8Unorm,
        filter: SamplerFilter::Nearest,
        address_mode: AddressMode::ClampToEdge,
        retention,
    }
}

#[test]
fn patches_coalesce_without_corrupting_other_rows_or_accepting_stale_uploads() {
    let mut textures = TextureRegistry::new();
    let spec = descriptor(KeepCpuReadable);
    assert_eq!(textures.create(spec, vec![0; 5]), Err(InvalidLength));
    let id = textures.create(spec, vec![1; 6]).unwrap();
    let ticket = textures.begin_upload(id, 10).unwrap();
    textures.finish_upload(ticket).unwrap();
    let strip = Rect {
        x: 1,
        y: 0,
        width: 1,
        height: 2,
    };
    let invalid = Rect {
        x: u32::MAX,
        ..strip
    };
    assert_eq!(
        textures.update_rect(id, invalid, &[0, 0]),
        Err(InvalidRegion)
    );
    assert_eq!(textures.update_rect(id, strip, &[0]), Err(InvalidLength));
    assert_eq!(textures.get(id).unwrap().dirty_rect(), None);
    assert_eq!(textures.get(id).unwrap().uploaded_generation(), Some(10));
    textures.update_rect(id, strip, &[2, 3]).unwrap();
    assert_eq!(textures.get(id).unwrap().dirty_rect(), Some(strip));
    let old = textures.begin_upload(id, 11).unwrap();
    textures.update_rect(id, Rect::full([1; 2]), &[4]).unwrap();
    assert_eq!(textures.finish_upload(old), Err(StaleUpload));
    let tex = textures.get(id).unwrap();
    assert_eq!(tex.pixels().unwrap(), &[4, 2, 1, 1, 3, 1]);
    assert_eq!(tex.dirty_rect(), Some(Rect::full([2; 2])));
    assert!(tex.uploaded_generation().is_none());
    assert_eq!(textures.begin_upload(id, 10), Err(StaleUpload));
    let current = textures.begin_upload(id, 11).unwrap();
    textures.finish_upload(current).unwrap();
    assert_eq!(textures.finish_upload(current), Err(StaleUpload));
}

#[test]
fn cpu_eviction_happens_only_after_the_matching_acknowledgement() {
    let mut textures = TextureRegistry::default();
    let desc = TextureDescriptor {
        format: TextureFormat::Rgba8UnormSrgb,
        ..descriptor(ReleaseAfterUpload)
    };
    let id = textures.create(desc, vec![0; 24]).unwrap();
    let late = textures.begin_upload(id, 1).unwrap();
    let ticket = textures.begin_upload(id, 2).unwrap();
    assert_eq!(textures.finish_upload(late), Err(StaleUpload));
    assert!(textures.get(id).unwrap().pixels().is_some());
    textures.finish_upload(ticket).unwrap();
    assert!(textures.get(id).unwrap().pixels().is_none());
    assert_eq!(
        textures.update_rect(id, Rect::full([1; 2]), &[1; 4]),
        Err(PixelsReleased)
    );
    textures.update(id, vec![255; 24]).unwrap();
    assert_eq!(
        textures.get(id).unwrap().dirty_rect(),
        Some(Rect::full(desc.size))
    );
    let pending = textures.begin_upload(id, 3).unwrap();
    textures.remove(id).unwrap();
    let replacement = textures.create(desc, vec![1; 24]).unwrap();
    assert_eq!(textures.finish_upload(pending), Err(InvalidId));
    assert_ne!(replacement, id);
    let mut materials = MaterialRegistry::new();
    let material = materials.insert(Material2dSpec {
        texture: Some(replacement),
        ..Default::default()
    });
    assert!(MaterialRegistry::new().get(material).is_none());
    materials.get_mut(material).unwrap().shader_key = 7;
    let spec = materials.remove(material).unwrap();
    assert_eq!(spec.shader_key, 7);
    assert_ne!(materials.insert(spec), material);
    let mut meshes = MeshRegistry::new();
    let mesh = meshes.insert([0, 1, 2]);
    let data = meshes.remove(mesh).unwrap();
    assert_ne!(meshes.insert(data), mesh);
    assert!(meshes.get_mut(mesh).is_none());
}

#[test]
fn capture_validates_order_size_generation_and_terminal_states() {
    let mut queue = CaptureQueue::new();
    let request = CaptureRequest {
        camera: 8,
        generation: 4,
        size: [2, 1],
    };
    assert_eq!(
        queue.enqueue(CaptureRequest {
            size: [0, 1],
            ..request
        }),
        Err(InvalidRegion)
    );
    let a = queue.enqueue(request).unwrap();
    let b = queue.enqueue(request).unwrap();
    let frame = || CapturedFrame {
        generation: 4,
        size: request.size,
        rgba8: vec![1; 8],
    };
    assert_eq!(queue.front(), Some(a));
    assert_eq!(queue.complete(a, frame()), Err(InvalidTransition));
    assert_eq!(queue.submit(b), Err(InvalidTransition));
    queue.submit(a).unwrap();
    queue.submit(b).unwrap();
    assert_eq!(
        queue.complete(
            a,
            CapturedFrame {
                generation: 3,
                ..frame()
            }
        ),
        Err(MismatchedFrame)
    );
    assert_eq!(
        queue.complete(
            a,
            CapturedFrame {
                size: [1, 2],
                ..frame()
            }
        ),
        Err(MismatchedFrame)
    );
    assert_eq!(
        queue.complete(
            a,
            CapturedFrame {
                rgba8: vec![1; 7],
                ..frame()
            }
        ),
        Err(InvalidLength)
    );
    assert_eq!(queue.state(a), Some(&CaptureState::Submitted));
    queue.fail(b, "lost".into()).unwrap();
    assert_eq!(queue.complete(b, frame()), Err(InvalidTransition));
    queue.complete(a, frame()).unwrap();
    assert_eq!(queue.fail(a, "late".into()), Err(InvalidTransition));
    assert_eq!(queue.remove(a), Some(CaptureState::Ready(frame())));
    let next = queue.enqueue(request).unwrap();
    assert_eq!(queue.complete(a, frame()), Err(InvalidId));
    assert_eq!(queue.front(), Some(next));
    queue.fail(next, "cancelled".into()).unwrap();
    assert!(queue.front().is_none());
    assert_eq!(queue.remove(b), Some(CaptureState::Failed("lost".into())));
}
