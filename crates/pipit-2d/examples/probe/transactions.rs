use super::*;

pub fn receipts(quad: &g::Program<'_>, store: &g::Program<'_>) -> Result<(), Error> {
    g::GraphicsDevice::with(quad, 512, |a| {
        let mut first = Submitter::new(a, quad, store)?;
        let v = view(1, CameraKey::WINDOW, CLEAR);
        let mut foreign = first.submit(&[Begin(v), Resolve], None)?;
        g::GraphicsDevice::with(quad, 512, |b| {
            let mut second = Submitter::new(b, quad, store)?;
            let id = full(&mut second, v);
            let own = second.submit(&[Begin(v), Resolve, Capture(id)], None)?;
            assert_eq!((foreign.submission(), own.submission()), (1, 1));
            let before = foreign;
            assert!(second.poll_gpu(&mut foreign, true).is_err());
            assert!(second.poll(&mut foreign, true).is_err());
            assert_eq!(foreign, before);
            assert_eq!(second.stats().download_maps, 0);
            let _ = finish(&mut second, own, 1)?;
            pixels(&mut second, id, SIZE, |_, _| BLACK);
            Ok(())
        })?;
        first.poll(&mut foreign, true)?;
        drop(first);
        let mut replacement = Submitter::new(a, quad, store)?;
        assert!(replacement.poll(&mut foreign, true).is_err());
        println!("receipt isolation: two devices at serial 1 + replacement");
        Ok(())
    })
}

pub fn captures(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let v = view(8, CameraKey::WINDOW, CLEAR);
    let _ = s.submit(&[Begin(v), Resolve], None)?;
    let old = full(s, v);
    let buffer = s.buffer(g::BufferKind::Storage, 16)?;
    let invalid = s.captures.buffer(buffer, 12, 8).unwrap();
    let next = View { generation: 2, ..v };
    let future = full(s, next);
    let commands = [
        upload(BufferId(0), &[0; 4]),
        Begin(next),
        Resolve,
        Capture(old),
        Capture(invalid),
        Capture(future),
    ];
    assert!(s.submit(&commands, None).is_err());
    assert_eq!(s.captures.state(old), Some(&CaptureState::Queued));
    assert!(s.captures.queued().eq([old, invalid, future]));
    let r = s.submit(&commands[3..], None)?;
    let _ = finish(s, r, 1)?;
    pixels(s, old, SIZE, |_, _| BLACK);
    assert!(matches!(
        s.captures.remove(invalid),
        Some(CaptureState::Failed(_))
    ));
    assert_eq!(s.captures.remove(future), Some(CaptureState::Stale));
    s.release_buffer(buffer)?;
    println!("capture rollback: gen1 queued -> ready, failed + stale FIFO");
    Ok(())
}

pub fn tight(quad: &g::Program<'_>, store: &g::Program<'_>, fault: &str) -> Result<(), Error> {
    g::GraphicsDevice::with(quad, 512, |gpu| {
        let mut s = Submitter::new(gpu, quad, store)?;
        let a = view(1, CameraKey::WINDOW, CLEAR);
        let b = view(2, CameraKey::WINDOW, CLEAR);
        let white = s
            .textures
            .create(desc([1; 2], TextureFormat::Rgba8Unorm), WHITE.to_vec())
            .unwrap();
        let textures = &[ImageSource::Texture(white)];
        let buffer = s.buffer(g::BufferKind::Storage, 512)?;
        let mut batch = Scene2dBatcher::default();
        let scene = batch.prepare(&a.camera, &[sprite()]).unwrap();
        let draw = Quads {
            scene: &scene,
            textures,
        };
        let _ = s.submit(&[UploadTexture(white)], None)?;
        let _ = s.submit(&[Begin(a), draw, Resolve], None)?;
        let original = [upload(buffer, &[0; 512]), Begin(a), draw, Resolve];
        assert_eq!(s.submit(&original, None)?.uploaded_instances, 0);
        let mut larger = Scene2dBatcher::default();
        let more = larger.prepare(&a.camera, &[sprite(); 3]).unwrap();
        let grow = Quads {
            scene: &more,
            textures,
        };
        let _ = s.submit(&[Begin(b), grow, Resolve], None)?;
        match fault {
            "" => {
                // Growth is prepared, then a recording error leaves A intact.
                assert!(
                    s.submit(
                        &[upload(BufferId(0), &[0; 4]), Begin(a), grow, Resolve],
                        None
                    )
                    .is_err()
                );
                assert!(!s.stats().recovery_required);
            }
            "submit" | "cancel" => {
                let mut changed = sprite();
                changed.instance.position[0] = 1.;
                let scene = larger.prepare(&b.camera, &[changed; 3]).unwrap();
                // An invalid sample fails recording *after* the instance write.
                let missing = &[ImageSource::Target {
                    camera: 42,
                    generation: 1,
                }];
                let update = Quads {
                    scene: &scene,
                    textures: if fault == "cancel" { missing } else { textures },
                };
                assert!(s.submit(&[Begin(b), update, Resolve], None).is_err());
                assert!(s.stats().recovery_required);
                s.recover()?;
                if fault == "submit" {
                    let load = view(b.camera_id, b.key, LoadOp::Load);
                    assert!(s.submit(&[Begin(load), Resolve], None).is_err());
                }
                let retry = Quads {
                    scene: &scene,
                    textures,
                };
                assert_eq!(
                    s.submit(&[Begin(b), retry, Resolve], None)?
                        .uploaded_instances,
                    1
                );
            }
            "host" => {
                assert!(s.submit(&[upload(buffer, &[1; 4])], None).is_err());
                assert!(s.stats().recovery_required);
                s.recover()?;
                assert!(s.submit(&[upload(buffer, &[2; 4])], None).is_err());
            }
            "patch" => patches(&mut s)?,
            _ => panic!("unknown probe fault"),
        }
        assert_eq!(s.submit(&original, None)?.uploaded_instances, 0);
        println!("512B camera A cache hit after rollback (fault={fault})");
        Ok(())
    })
}

// Both tickets are prepared but the second patch cannot fit. A failed cancel
// must require a full upload of only the first, not the untouched second.
fn patches(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let mut image = || {
        let id = s
            .textures
            .create(desc(SIZE, TextureFormat::R8Unorm), vec![0; 512])
            .unwrap();
        let _ = s.submit(&[UploadTexture(id)], None)?;
        s.textures
            .update_rect(id, Rect::full([1; 2]), &[255])
            .unwrap();
        Ok::<_, Error>(UploadTexture(id))
    };
    let commands = [image()?, image()?];
    assert!(s.submit(&commands, None).is_err());
    assert!(s.stats().recovery_required);
    s.recover()?;
    assert_eq!(s.submit(&commands[..1], None)?.uploaded_texture_bytes, 512);
    assert_eq!(s.submit(&commands[1..], None)?.uploaded_texture_bytes, 1);
    Ok(())
}

pub fn aliases(
    quad: &g::Program<'_>,
    store: &g::Program<'_>,
    paint: &g::Program<'_>,
) -> Result<(), Error> {
    g::GraphicsDevice::with(store, 4096, |gpu| {
        let mut q = Submitter::new(gpu, quad, store)?;
        let keys = 1..=11;
        for k in keys.clone() {
            q.register(k, paint, &[])?;
        }
        let views = [
            CameraKey::WINDOW,
            CameraKey::OFFSCREEN,
            CameraKey::LINEAR,
            CameraKey::perspective(1., 0.1, 100.),
        ];
        let mut coverage = vec![];
        for _ in 0..8 {
            for (i, key) in views.into_iter().enumerate() {
                let mut commands = vec![Begin(view(i as u64 + 1, key, CLEAR))];
                commands.extend(keys.clone().map(|shader| Custom {
                    material: Material {
                        shader,
                        blend: BlendMode::Opaque,
                        vertex: &[],
                        fragment: &[Binding::Uniform(0, &[0; 112])],
                    },
                    vertices: 3,
                    instances: 1,
                }));
                commands.push(Resolve);
                let r = q.submit(&commands, None)?;
                assert_eq!(r.drawn_objects, 11);
                coverage.push(keys.clone().filter(|&k| r.drew_shader(k)).count());
            }
        }
        assert_eq!(coverage, [1; 32]);
        Ok(())
    })
}
