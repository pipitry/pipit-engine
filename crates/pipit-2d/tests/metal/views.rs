use super::*;

pub(super) fn redirect_and_poll(s: &mut Session) -> Result<(), Error> {
    let a = view(800, [4; 2], CameraKey::WINDOW);
    let commands = [Begin(a), Resolve];
    let tex = s.textures.placeholder().unwrap();
    s.textures.update(tex, vec![255; 4]).unwrap();
    let buffer = s.buffer(g::BufferKind::Storage, 16)?;
    let mut r = s.submit(&[UploadTexture(tex), Begin(a), Resolve], None)?;
    assert_eq!((r.live_targets, r.live_textures, r.live_buffers), (1, 1, 1));
    let token = s.reserve().unwrap();
    assert!(matches!(
        s.submit_into(token, &commands, (801, 1)),
        Err(Error::Graphics("redirect source still has an active attachment"))
    ));
    assert!(s.has_target(800) && !s.has_target(801));
    s.retire_camera(800);
    s.textures.remove(tex);
    s.collect_unused();
    s.release_buffer(buffer)?;
    s.poll_gpu(&mut r, true)?;
    assert_eq!((r.live_targets, r.live_textures, r.live_buffers), (0, 0, 0));
    let token = s.reserve().unwrap();
    let direct = view(802, [4; 2], CameraKey::WINDOW);
    let mut redirected = s.submit_into(token, &[Begin(direct), Resolve], (801, 1))?;
    assert!(!s.has_target(802) && s.has_target(801));
    s.retire_camera(801);
    s.poll_gpu(&mut redirected, true)
}

fn layer(id: u64, load: LoadOp) -> View {
    let size = [16, 8];
    let rect = Rect::full(size);
    let mut v = view(
        id,
        size,
        CameraKey {
            samples: SampleCount::X4,
            ..CameraKey::WINDOW
        },
    );
    v.camera = Camera2d::new(size, rect, rect.into(), [0.; 2], 1., load).unwrap();
    v
}

fn shot(
    s: &mut Session<'_, '_, '_>,
    v: View,
    draw: Option<FrameCommand<'_>>,
) -> Result<(Vec<u8>, RenderReceipt), Error> {
    let id = capture(s, v);
    let mut commands = vec![Begin(v)];
    commands.extend(draw);
    commands.extend([Resolve, Capture(id)]);
    let mut r = s.submit(&commands, None)?;
    assert!(r.view_submitted && r.submitted);
    s.poll(&mut r, true)?;
    assert_eq!(r.completed_captures, 1);
    Ok((pixels(s, id), r))
}

fn sprite(size: f32, color: [f32; 4]) -> Sprite2d {
    Sprite2d {
        instance: QuadInstance {
            size: [size; 2],
            color,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn quads(
    s: &mut Session<'_, '_, '_>,
    v: View,
    tex: TextureId,
    sprites: &[Sprite2d],
) -> Result<(Vec<u8>, RenderReceipt), Error> {
    let mut batch = Scene2dBatcher::default();
    let scene = batch.prepare(&v.camera, sprites).unwrap();
    shot(
        s,
        v,
        Some(Quads {
            scene: &scene,
            textures: &[ImageSource::Texture(tex)],
        }),
    )
}

pub fn history(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let tex = s.textures.placeholder().unwrap();
    s.textures.update(tex, vec![255; 4]).unwrap();
    let first = |i: u64| layer(i, LoadOp::Clear([0., (i - 10) as f32 / 4., 0., 1.]));
    // Retire at the fence between unrelated views instead of borrowing live history.
    for generation in 1..=3 {
        for i in 10..15 {
            let (rgba, r) = shot(
                s,
                View {
                    generation,
                    ..first(i)
                },
                None,
            )?;
            assert_eq!((r.msaa_attachments, r.msaa_peak_attachments), (1, 1));
            assert!(rgba[1].abs_diff(((i - 10) * 255 / 4) as u8) <= 1);
            s.release_target(i);
            assert!(!s.has_target(i));
        }
    }
    let edge = [sprite(5., [1.; 4])];
    let mut history = vec![];
    for i in 10..15 {
        let v = View {
            generation: 4,
            ..first(i)
        };
        let (rgba, r) = quads(s, v, tex, &edge)?;
        assert!(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .any(|p| (1..255).contains(&p[0]))
        );
        assert!(rgba[1].abs_diff(((i - 10) * 255 / 4) as u8) <= 1);
        assert_eq!(rgba[288..292], [255; 4]);
        assert_eq!(r.msaa_attachments, history.len() + 1);
        history.push(rgba);
    }
    for _ in 0..2 {
        for (i, expected) in history.iter().enumerate() {
            let v = View {
                generation: 4,
                ..layer(10 + i as u64, LoadOp::Load)
            };
            let (empty, r) = shot(s, v, None)?;
            assert_eq!(&empty, expected);
            assert_eq!((r.msaa_attachments, r.msaa_peak_attachments), (5, 5));
            // A load with a different sample count cannot replace the live attachment.
            let off = View {
                key: CameraKey::WINDOW,
                ..v
            };
            assert!(s.submit(&[Begin(off), Resolve], None).is_err());
            let (again, _) = quads(s, v, tex, &edge)?;
            assert_eq!(
                &again, expected,
                "same-edge overlay changed sample coverage"
            );
        }
    }
    for i in 10..15 {
        s.release_target(i);
    }
    for _ in 0..8 {
        let idle = s.submit(&[], None)?;
        assert!(!idle.submitted);
        assert_eq!(idle.msaa_attachments, 0);
        assert_eq!(idle.tracked_cameras, 5);
    }
    println!("Metal MSAA: ordered peak 1, five live histories, repeated edges unchanged, idle 0");
    Ok(())
}

pub fn growth_and_sampling(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let tex = s.textures.placeholder().unwrap();
    let dst = |id| view(id, [8, 8], CameraKey::WINDOW);
    let (transparent, _) = quads(s, dst(20), tex, &[sprite(8., [1.; 4])])?;
    assert_eq!(transparent, [0, 0, 0, 255].repeat(64));
    s.textures.update(tex, vec![255; 4]).unwrap();
    // Queue both cameras before waiting. An overwritten first stream must not
    // escape detection by submitting, fencing and reading each view in turn.
    for (round, n) in [1, 32, 32, 1].into_iter().enumerate() {
        let mut pending = Vec::new();
        for (i, count, expected) in [(20, 1, [255, 0, 0, 255]), (21, n, [0, 255, 0, 255])] {
            let color = expected.map(|x| x as f32 / 255.);
            let v = dst(i);
            let mut batch = Scene2dBatcher::default();
            let scene = batch
                .prepare(&v.camera, &vec![sprite(8., color); count])
                .unwrap();
            let id = capture(s, v);
            let draw = Quads {
                scene: &scene,
                textures: &[ImageSource::Texture(tex)],
            };
            let r = s.submit(&[Begin(v), draw, Resolve, Capture(id)], None)?;
            assert_eq!(r.drawn_objects, count as u64);
            assert_eq!(
                r.uploaded_instances,
                usize::from(round == 0 || (i == 21 && round == 1))
            );
            pending.push((r, id, expected));
        }
        for (mut r, id, expected) in pending.into_iter().rev() {
            s.poll(&mut r, true)?;
            assert_eq!(pixels(s, id), expected.repeat(64));
        }
    }
    let mut values = vec![];
    for filter in [SamplerFilter::default(), SamplerFilter::Linear] {
        let d = TextureDescriptor {
            size: [2, 1],
            filter,
            format: TextureFormat::Rgba8UnormSrgb,
            address_mode: AddressMode::ClampToEdge,
            retention: PixelRetention::KeepCpuReadable,
        };
        let id = s
            .textures
            .create(d, vec![0, 0, 0, 255, 255, 255, 255, 255])
            .unwrap();
        let (rgba, _) = quads(s, dst(20), id, &[sprite(8., [1.; 4])])?;
        values.push(rgba[(4 * 8 + 3) * 4]);
    }
    assert_eq!(values[0], 0);
    assert!((1..255).contains(&values[1]));
    println!("Metal: disjoint 1/32/1 ranges; nearest vs linear {values:?}");
    Ok(())
}

pub fn grades(s: &mut Session<'_, '_, '_>) -> Result<(), Error> {
    let mut src = view(30, [8, 8], CameraKey::WINDOW);
    let full = Rect::full([8, 8]);
    src.camera = Camera2d::new(
        [8, 8],
        full,
        full.into(),
        [0.; 2],
        1.,
        LoadOp::Clear([1.; 4]),
    )
    .unwrap();
    let _ = s.submit(&[Begin(src), Resolve], None)?;
    let image = ImageSource::Target {
        camera: 30,
        generation: 1,
    };
    let mut arena = UniformArena::with_capacity(16);
    for dark in [0, 1] {
        arena.clear();
        let ranges = [0, 1].map(|i| {
            arena.push(&PresentUniform {
                grayscale: 1.,
                brightness: f32::from(i != dark),
                ..Default::default()
            })
        });
        let mut pending = vec![];
        for (i, range) in ranges.into_iter().enumerate() {
            let v = view(31 + i as u64, [8, 8], CameraKey::WINDOW);
            let id = capture(s, v);
            let material = Material {
                shader: 1,
                blend: BlendMode::Opaque,
                vertex: &[],
                fragment: &[
                    Binding::Sampled(0, image),
                    Binding::Uniform(0, arena.get(range).unwrap()),
                ],
            };
            let draw = Custom {
                material,
                vertices: 3,
                instances: 1,
            };
            pending.push((id, s.submit(&[Begin(v), draw, Resolve, Capture(id)], None)?));
        }
        for (i, (id, mut r)) in pending.into_iter().enumerate().rev() {
            s.poll(&mut r, true)?;
            let expected = if i == dark { [0, 0, 0, 255] } else { [255; 4] };
            assert_eq!(pixels(s, id), expected.repeat(64));
        }
    }
    println!("Metal: independent grade uniforms after view reuse");
    Ok(())
}
