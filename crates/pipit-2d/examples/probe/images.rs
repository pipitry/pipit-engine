use super::*;

fn capture_quad(
    s: &mut Session<'_, '_, '_>,
    v: View,
    scene: &PreparedScene<'_>,
    texture: TextureId,
) -> Result<(CaptureId, RenderReceipt), Error> {
    let id = full(s, v);
    let draw = Quads {
        scene,
        textures: &[ImageSource::Texture(texture)],
    };
    let receipt = s.submit(&[Begin(v), draw, Resolve, Capture(id)], None)?;
    Ok((id, receipt))
}

pub fn cameras<'id>(
    s: &mut Session<'_, 'id, '_>,
    window: &mut g::ClaimedWindow<'_, 'id>,
    white: TextureId,
) -> Result<(), Error> {
    let mut batcher = Scene2dBatcher::default();
    let mut quad = sprite();
    quad.instance = quad.instance.with_tint([1., 0., 0., 0.5]);
    for (id, key, value) in [
        (1, CameraKey::WINDOW, 128),
        (2, CameraKey::OFFSCREEN, 128),
        (3, CameraKey::LINEAR, 188),
    ] {
        let v = view(id, key, CLEAR);
        let scene = batcher.prepare(&v.camera, &[quad]).expect("quad");
        let (c, r) = capture_quad(s, v, &scene, white)?;
        assert_eq!(
            (r.drawn_objects, r.largest_batch, r.camera_id),
            (1, 1, Some(id))
        );
        assert!(r.view_submitted && !r.presented);
        let r = finish(s, r, 1)?;
        pixels(s, c, SIZE, |_, _| [value, 0, 0, 255]);
        println!("{key:?} 512/512 red={value}, {r:?}");
    }
    let v = view(1, CameraKey::WINDOW, CLEAR);
    let scene = batcher.prepare(&v.camera, &[sprite()]).expect("quad");
    let draw = Quads {
        scene: &scene,
        textures: &[ImageSource::Target {
            camera: 2,
            generation: 1,
        }],
    };
    let main = full(s, v);
    let off = full(s, view(3, CameraKey::LINEAR, CLEAR));
    let region = s
        .captures
        .region(
            request(v),
            Rect {
                x: 2,
                y: 3,
                width: 7,
                height: 5,
            },
        )
        .expect("region");
    let buffer = s.buffer(g::BufferKind::Storage, 64)?;
    let bytes = s.captures.buffer(buffer, 8, 24).expect("range");
    let before = s.stats();
    let r = s.submit(
        &[
            Compute {
                kernel: 0,
                groups: [16, 1, 1],
                bindings: &[Binding::WriteStorage(0, buffer)],
            },
            Begin(v),
            draw,
            Resolve,
            Capture(main),
            Capture(off),
            Capture(region),
            Capture(bytes),
            Present(1),
        ],
        Some(window),
    )?;
    assert!(r.presented && r.view_submitted && !r.gpu_completed());
    assert_eq!(s.captures.state(main), Some(&CaptureState::Submitted));
    assert_eq!(s.stats().download_maps, before.download_maps);
    let mut r = r;
    s.poll_gpu(&mut r, true)?;
    assert!(r.gpu_completed() && r.completed_captures == 0);
    assert_eq!(s.stats().download_maps, before.download_maps);
    s.poll(&mut r, false)?;
    if s.captures_pending() {
        s.poll(&mut r, true)?;
    }
    assert_eq!(r.completed_captures, 4);
    assert_eq!(s.stats().downloads - before.downloads, 4);
    assert_eq!(s.stats().download_maps - before.download_maps, 4);
    println!("four captures & blit: {r:?}");
    pixels(s, main, SIZE, |_, _| [128, 0, 0, 255]);
    pixels(s, off, SIZE, |_, _| [188, 0, 0, 255]);
    pixels(s, region, [7, 5], |_, _| [128, 0, 0, 255]);
    let expected = (2..8)
        .flat_map(|i| (0x12340000u32 + i).to_ne_bytes())
        .collect();
    assert_eq!(
        s.captures.remove(bytes),
        Some(CaptureState::BufferReady(expected))
    );
    let odd = s.captures.buffer(buffer, 5, 19).expect("odd range");
    let r = s.submit(&[Capture(odd)], None)?;
    let _ = finish(s, r, 1)?;
    let bytes: Vec<_> = (0..16)
        .flat_map(|i| (0x12340000u32 + i).to_ne_bytes())
        .collect();
    assert_eq!(
        s.captures.remove(odd),
        Some(CaptureState::BufferReady(bytes[5..24].to_vec()))
    );
    s.release_buffer(buffer)?;
    Ok(())
}

pub fn patch(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let v = view(1, CameraKey::WINDOW, CLEAR);
    let atlas = s
        .textures
        .create(desc(SIZE, TextureFormat::R8Unorm), vec![0; 512])
        .expect("mask");
    let mut mask = sprite();
    mask.instance.flags = QuadInstance::MASK_RED;
    let mut cache = Scene2dBatcher::default();
    let scene = cache.prepare(&v.camera, &[mask]).expect("quad");
    let draw = Quads {
        scene: &scene,
        textures: &[ImageSource::Texture(atlas)],
    };
    let initial = s.submit(&[Begin(v), draw, Resolve], None)?;
    assert_eq!(initial.uploaded_texture_bytes, 512);
    let dirty = Rect {
        x: 3,
        y: 2,
        width: 5,
        height: 3,
    };
    s.textures
        .update_rect(atlas, dirty, &[255; 15])
        .expect("patch");
    let all = full(s, v);
    let crop = s
        .captures
        .region(
            request(v),
            Rect {
                x: 1,
                y: 1,
                width: 9,
                height: 7,
            },
        )
        .expect("region");
    let r = s.submit(
        &[Begin(v), draw, Resolve, Capture(all), Capture(crop)],
        None,
    )?;
    assert_eq!(
        (
            r.uploaded_textures,
            r.uploaded_texture_bytes,
            r.uploaded_instances
        ),
        (1, 15, 0)
    );
    let _ = finish(s, r, 2)?;
    let expected = |x, y| {
        if (3..8).contains(&x) && (2..5).contains(&y) {
            WHITE
        } else {
            BLACK
        }
    };
    pixels(s, all, SIZE, expected);
    pixels(s, crop, [9, 7], |x, y| expected(x + 1, y + 1));
    println!("R8 patch=15/512 bytes, 512/512 and top-down 63/63 crop");
    Ok(())
}

pub fn compressed(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    use TextureFormat::*;
    let mut cache = Scene2dBatcher::default();
    let size = [37, 29];
    let vp = Rect::full(size);
    let v = View {
        camera: Camera2d::new(size, vp, vp.into(), [0.; 2], 1., CLEAR).expect("odd size"),
        ..view(6, CameraKey::WINDOW, CLEAR)
    };
    let mut tile = sprite();
    tile.instance.size = [37., 29.];
    let scene = cache.prepare(&v.camera, &[tile]).expect("quad");
    for f in [Bc7Unorm, Bc7UnormSrgb, Astc4x4Unorm, Astc4x4UnormSrgb] {
        let d = desc([37, 29], f);
        let mut block = [255; 16];
        if matches!(f, Bc7Unorm | Bc7UnormSrgb) {
            block[0] = 0xc0;
        } else {
            block[..2].copy_from_slice(&[0xfc, 0xfd]);
        }
        let mut data = block.repeat(79);
        // The last complete block represents only the bottom-right texel.
        let red = if matches!(f, Bc7Unorm | Bc7UnormSrgb) {
            // Mode 5, rotation zero, red and alpha endpoints at maximum.
            (0x20u128 | (0x3fff << 8) | (0xffff << 50)).to_le_bytes()
        } else {
            let mut red = block;
            red[10..14].fill(0);
            red
        };
        data.extend(red);
        let fallback = || {
            let mut v = WHITE.repeat(37 * 29);
            v[4292 - 4..].copy_from_slice(&RED);
            v
        };
        assert_eq!(f.byte_len(d.size), Some(1280));
        assert_eq!(
            s.texture(d, vec![0; 1279], Vec::new),
            Err(ResourceError::InvalidLength)
        );
        let supported = s.supports(f);
        let tex = s.texture(d, data.clone(), fallback).expect("blocks");
        let (c, r) = capture_quad(s, v, &scene, tex)?;
        assert_eq!(
            r.uploaded_texture_bytes,
            if supported { 1280 } else { 4292 }
        );
        let _ = finish(s, r, 1)?;
        let expected = |x, y| if (x, y) == (36, 28) { RED } else { WHITE };
        pixels(s, c, size, expected);
        let rgba = s
            .textures
            .create_with_fallback(d, data, false, fallback)
            .expect("force fallback");
        let (c, r2) = capture_quad(s, v, &scene, rgba)?;
        assert_eq!(r2.uploaded_texture_bytes, 4292);
        let _ = finish(s, r2, 1)?;
        pixels(s, c, size, expected);
        s.textures.remove(rgba);
        println!(
            "{f:?}: supported={supported} 37x29 {} bytes 1073/1073 + forced RGBA8 4292B 1073/1073",
            r.uploaded_texture_bytes
        );
        s.textures.remove(tex);
    }
    Ok(())
}

pub fn late(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let v = view(2, CameraKey::OFFSCREEN, CLEAR);
    let old = full(s, v);
    let cancel = full(s, v);
    let before = s.stats();
    let r = s.submit(&[Capture(old), Capture(cancel)], None)?;
    assert!(!r.view_submitted && !r.presented && r.camera_id.is_none());
    s.captures.cancel(cancel).expect("cancel");
    let new = View { generation: 2, ..v };
    let _ = s.submit(&[Begin(new), Resolve], None)?;
    let _ = finish(s, r, 0)?;
    assert_eq!(s.captures.remove(old), Some(CaptureState::Stale));
    assert_eq!(s.captures.remove(cancel), Some(CaptureState::Cancelled));
    let outdated = full(s, v);
    assert!(!s.submit(&[Capture(outdated)], None)?.submitted);
    assert_eq!(s.captures.remove(outdated), Some(CaptureState::Stale));
    assert_eq!(before.download_maps, s.stats().download_maps);
    assert_eq!(s.stats().downloads - before.downloads, 2);
    assert!(s.submit(&[Begin(v), Resolve], None).is_err());
    let idle = s.stats();
    let r = s.submit(&[], None)?;
    assert!(!r.submitted && !r.view_submitted && !r.gpu_completed() && !r.presented);
    assert_eq!(idle, s.stats());
    println!("late: stale + cancelled; maps=0, idle downloads=0");
    Ok(())
}

pub fn retry(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let v = view(7, CameraKey::WINDOW, CLEAR);
    let mut cache = Scene2dBatcher::default();
    let mut d = desc([1; 2], TextureFormat::Rgba8UnormSrgb);
    d.retention = PixelRetention::ReleaseAfterUpload;
    for (decode, red) in [(true, 128), (false, 188)] {
        let image = s
            .textures
            .create_sampled(d, vec![128, 0, 0, 255], decode)
            .expect("sample");
        let scene = cache.prepare(&v.camera, &[sprite()]).expect("quad");
        let draw = Quads {
            scene: &scene,
            textures: &[ImageSource::Texture(image)],
        };
        let id = full(s, v);
        let bad = Custom {
            material: Material {
                shader: 2,
                blend: BlendMode::Opaque,
                vertex: &[],
                fragment: &[],
            },
            vertices: 3,
            instances: 1,
        };
        let before = s.stats();
        assert!(
            s.submit(&[Begin(v), draw, bad, Resolve, Capture(id)], None)
                .is_err()
        );
        assert_eq!(before.submitted, s.stats().submitted);
        assert_eq!(s.captures.state(id), Some(&CaptureState::Queued));
        assert!(s.textures.get(image).expect("texture").pixels().is_some());
        let r = s.submit(&[Begin(v), draw, Resolve, Capture(id)], None)?;
        assert!(s.textures.get(image).expect("texture").pixels().is_none());
        assert_eq!(r.uploaded_textures, 1);
        let _ = finish(s, r, 1)?;
        pixels(s, id, SIZE, |_, _| [red, 0, 0, 255]);
    }
    println!("rollback and retry: decoded=128, raw=188; 512/512 each");
    Ok(())
}

pub fn transparent(s: &mut Session<'_, '_, '_>, white: TextureId) -> Result<(), Error> {
    let mut batch = Scene2dBatcher::default();
    let clear = LoadOp::Clear([0.; 4]);
    for (i, (src, dst)) in [
        (CameraKey::OFFSCREEN, CameraKey::LINEAR),
        (CameraKey::OFFSCREEN, CameraKey::WINDOW),
        (CameraKey::LINEAR, CameraKey::WINDOW),
    ]
    .into_iter()
    .enumerate()
    {
        let from = view(10 + 2 * i as u64, src, clear);
        let to = view(from.camera_id + 1, dst, clear);
        let mut red = sprite();
        red.instance = red.instance.with_tint([1., 0., 0., 0.5]);
        red.scissor = Some(Rect {
            width: SIZE[0] / 2,
            ..Rect::full(SIZE)
        });
        let scene = batch.prepare(&from.camera, &[red]).unwrap();
        let _ = s.submit(
            &[
                Begin(from),
                Quads {
                    scene: &scene,
                    textures: &[ImageSource::Texture(white)],
                },
                Resolve,
            ],
            None,
        )?;
        for flags in [0, QuadInstance::PREMULTIPLIED] {
            let mut layer = sprite();
            layer.instance.flags = flags;
            let scene = batch.prepare(&to.camera, &[layer]).unwrap();
            let id = full(s, to);
            let draw = Quads {
                scene: &scene,
                textures: &[ImageSource::Target {
                    camera: from.camera_id,
                    generation: 1,
                }],
            };
            let r = s.submit(&[Begin(to), draw, Resolve, Capture(id)], None)?;
            let _ = finish(s, r, 1)?;
            // A pure red over transparent black is alpha in the destination's
            // blend space. Only a linear attachment encodes that result on store.
            let a = 128.0_f64 / 255.;
            let stored = if dst == CameraKey::LINEAR {
                1.055 * a.powf(1. / 2.4) - 0.055
            } else {
                a
            };
            let expected = [(255. * stored).round() as u8, 0, 0, 128];
            pixels(
                s,
                id,
                SIZE,
                |x, _| if x < SIZE[0] / 2 { expected } else { [0; 4] },
            );
            println!(
                "transparent {src:?} -> {dst:?}: {expected:?} + zero alpha flags={flags}, 512/512"
            );
        }
    }
    Ok(())
}

// Reference works from the stored bytes (not a hardware-filtered sample).
fn reference(a: Rgba8, b: Rgba8, weight: f64, dst: CameraKey) -> Rgba8 {
    let linear = |c: u8, alpha: u8| {
        if alpha == 0 {
            return 0.;
        }
        let x = f64::from(c) / f64::from(alpha);
        let d = if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        };
        f64::from(alpha) * d
    };
    let srgb = |x: f64| {
        if x <= 0.0031308 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        }
    };
    let mix = |x, y| weight * x + (1. - weight) * y;
    let alpha = mix(f64::from(a[3]), f64::from(b[3]));
    std::array::from_fn(|i| {
        if i == 3 || alpha == 0. {
            return alpha.round() as u8;
        }
        let c = mix(linear(a[i], a[3]), linear(b[i], b[3]));
        let scale = if dst == CameraKey::LINEAR {
            255.
        } else {
            alpha
        };
        (scale * srgb(c / scale)).round() as u8
    })
}

pub fn filtered(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let vp = Rect::full([2, 2]);
    let mut batch = Scene2dBatcher::default();
    // Offset by half a destination pixel so (16,8) hits the exact texel midpoint.
    let mut layer = sprite();
    layer.instance.uv = [-1. / 64., -1. / 32., 63. / 64., 31. / 32.];
    let keys = [
        CameraKey::OFFSCREEN,
        CameraKey::perspective(std::f32::consts::FRAC_PI_2, 1., 10.),
        CameraKey::WINDOW,
    ];
    for (n, key) in keys.into_iter().enumerate() {
        let camera = 40 + n as u64;
        for (a, b, corner) in [
            ([64, 0, 0, 128], [0; 4], false),
            ([128, 0, 0, 128], [0, 0, 64, 64], true),
        ] {
            let clear = LoadOp::Clear(b.map(|v| f32::from(v) / 255.));
            let from = View {
                camera: Camera2d::new([2, 2], vp, vp.into(), [0.; 2], 1., clear).unwrap(),
                ..view(camera, key, clear)
            };
            mesh::edge(s, from, a, corner)?;
            for dst in [CameraKey::LINEAR, CameraKey::WINDOW] {
                let to = view(
                    if dst == CameraKey::LINEAR { 43 } else { 44 },
                    dst,
                    LoadOp::Clear([0.; 4]),
                );
                let scene = batch.prepare(&to.camera, &[layer]).unwrap();
                let draw = Quads {
                    scene: &scene,
                    textures: &[ImageSource::Target {
                        camera,
                        generation: 1,
                    }],
                };
                let id = full(s, to);
                let r = s.submit(&[Begin(to), draw, Resolve, Capture(id)], None)?;
                let _ = finish(s, r, 1)?;
                let Some(CaptureState::Ready(frame)) = s.captures.remove(id) else {
                    panic!("no filtered capture")
                };
                assert_eq!(frame.size, SIZE);
                let (pixels, tail) = frame.rgba8.as_chunks::<4>();
                assert!(tail.is_empty() && pixels.len() == 512);
                println!(
                    "filtered {key:?} -> {dst:?} corner={corner} mid={:?} horizontal={:?}",
                    pixels[8 * 32 + 16],
                    pixels[16]
                );
                if !corner && dst == CameraKey::LINEAR {
                    // Ideal alpha 0.5 gives 65.40; stored 128/255 gives 65.53.
                    assert!(pixels[8 * 32 + 16][0].abs_diff(65) <= 1);
                }
                for (i, pixel) in pixels.iter().enumerate() {
                    let x = (i % 32) as f64 / 16.;
                    let y = (i / 32) as f64 / 8.;
                    let mut weight = (1.5 - x).clamp(0., 1.);
                    if corner {
                        weight *= (1.5 - y).clamp(0., 1.);
                    }
                    let expected = reference(a, b, weight, dst);
                    assert!(
                        pixel
                            .iter()
                            .zip(expected)
                            .all(|(&actual, want)| actual.abs_diff(want) <= 1),
                        "pixel {i}: {pixel:?} vs {expected:?}"
                    );
                }
            }
        }
        s.release_target(camera);
    }
    Ok(())
}
