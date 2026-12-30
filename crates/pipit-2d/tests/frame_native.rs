use pipit_2d::native::{resources::*, *};

#[test]
fn deferred_texture_is_nearest_transparent_until_replaced() {
    let mut registry = TextureRegistry::new();
    let id = registry.placeholder().unwrap();
    let tex = registry.get(id).unwrap();
    assert_eq!(tex.descriptor().size, [1, 1]);
    assert_eq!(tex.descriptor().filter, SamplerFilter::Nearest);
    assert_eq!(tex.pixels().unwrap(), [0; 4]);
    let ticket = registry.begin_upload(id, 1).unwrap();
    registry.update(id, vec![7, 8, 9, 255]).unwrap();
    assert!(registry.finish_upload(ticket).is_err());
    assert_eq!(registry.get(id).unwrap().pixels().unwrap(), [7, 8, 9, 255]);
}

#[test]
fn shrinking_the_quad_stream_reuses_storage_but_never_uploads_an_old_tail() {
    let rect = Rect::full([80, 40]);
    let camera = Camera2d::new([80, 40], rect, rect.into(), [0.; 2], 1., LoadOp::Load).unwrap();
    let mut batch = Scene2dBatcher::with_capacity(1);
    let sprites = [Sprite2d::default(); 32];
    let full = batch.prepare(&camera, &sprites).unwrap();
    let ptr = full.instances.as_ptr();
    assert_eq!(full.upload().unwrap().len(), 32 * 80);
    let mut changed = sprites;
    changed[0].instance.position = [-3., 2.];
    for n in [1, 0, 32] {
        let frame = batch.prepare(&camera, &changed[..n]).unwrap();
        assert_eq!(frame.instances.as_ptr(), ptr);
        assert_eq!(frame.instances.len(), n);
        assert_eq!(frame.upload().map(<[u8]>::len), (n != 0).then_some(n * 80));
        assert!(
            frame
                .instances
                .iter()
                .zip(&changed)
                .all(|(a, b)| *a == b.instance)
        );
    }
}

#[test]
fn transformed_parent_clips_intersect_and_singular_ancestors_exclude_every_point() {
    let outer = GlobalTransform2d::from(Transform2d::from_xyz(15., 20., 0.));
    let inner = outer.mul_transform(Transform2d::from_xyz(10., 0., 0.));
    let collapsed = inner.mul_transform(Transform2d {
        scale: [0., 1.],
        ..Default::default()
    });
    let inside = |parent: GlobalTransform2d, p| {
        parent
            .inverse_transform_point(p)
            .is_some_and(|xy| xy.into_iter().all(|v| (-10.0..10.0).contains(&v)))
    };
    let clip = Rect {
        x: 5,
        y: 10,
        width: 20,
        height: 20,
    }
    .intersection(Rect {
        x: 15,
        y: 10,
        width: 20,
        height: 20,
    })
    .unwrap();
    for x in 0..40 {
        for y in 0..32 {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            assert_eq!(
                inside(outer, p) && inside(inner, p),
                clip.intersection(Rect {
                    x,
                    y,
                    width: 1,
                    height: 1
                })
                .is_some()
            );
            assert!(!inside(collapsed, p));
        }
    }
}

#[test]
fn late_resize_rebounds_viewport_and_nested_scissors_before_batching() {
    let target = [2880, 1200];
    let stale = Viewport::full([2560, 1440]);
    let make = |v: Viewport| Camera2d::new(target, v, v.into(), [0.; 2], 1., LoadOp::Load);
    assert!(make(stale).is_none());
    let view = stale.intersection(Rect::full(target)).unwrap();
    assert_eq!(view, Rect::full([2560, 1200]));
    let panel = Rect {
        x: 100,
        y: 100,
        width: 2600,
        height: 1200,
    }
    .intersection(view)
    .unwrap();
    assert_eq!([panel.width, panel.height], [2460, 1100]);
    for outside in [
        Rect {
            x: 50,
            y: 1200,
            width: 50,
            height: 200,
        },
        Rect {
            x: 2700,
            y: 0,
            width: 100,
            height: 900,
        },
    ] {
        assert!(view.intersection(outside).is_none());
    }
    let camera = make(view).unwrap().with_scissor(panel).unwrap();
    let mut batch = Scene2dBatcher::default();
    let scene = batch.prepare(&camera, &[Sprite2d::default()]).unwrap();
    assert_eq!(scene.batches[0].scissor, panel);
}

#[test]
fn logical_camera_order_skips_offscreen_and_excludes_right_and_bottom() {
    let size = [240, 160];
    let full = Rect::full(size);
    let front = Rect {
        x: 40,
        y: 0,
        width: 80,
        height: 80,
    };
    let views = [full, front, full]
        .map(|v| Camera2d::new(size, v, v.into(), [0.; 2], 1., LoadOp::Load).unwrap());
    let hit = |p| {
        let passes = views
            .iter()
            .enumerate()
            .map(|(id, camera)| (id, (id != 2).then_some(camera)));
        Camera2d::pick(p, passes).map(|(id, _)| id)
    };
    assert_eq!(
        Camera2d::pick(
            [70., 25.],
            [(99, Some(&views[0])), (-5, Some(&views[1])), (120, None)].into_iter()
        ),
        Some((-5, [-10., 15.]))
    );
    for (p, expected) in [
        ([40., 0.], Some(1)),
        ([119.99, 79.99], Some(1)),
        ([120., 25.], Some(0)),
        ([60., 80.], Some(0)),
        ([240., 20.], None),
    ] {
        assert_eq!(hit(p), expected);
    }
    #[cfg(feature = "sdl")]
    {
        use pipit_sdl::window::{Event, Metrics, Phase::*, WindowState};
        let mut state = WindowState::new(
            Metrics {
                logical: [240, 160],
                pixels: [240, 160],
                scale: 1.,
            },
            true,
            false,
        );
        for (finger, phase, x, expected) in [
            (7, Down, 70., [Some(1), None]),
            (2, Down, 120., [Some(1), Some(0)]),
            (7, Up, 70., [None, Some(0)]),
            (2, Cancel, 120., [None, None]),
        ] {
            state.reduce(&Event::Touch {
                device: 3,
                finger,
                phase,
                position: [x / 240., 25. / 160.],
                delta: [0.; 2],
                pressure: 1.,
            });
            assert_eq!(
                [7, 2].map(|id| state
                    .touch(3, id)
                    .and_then(|[u, v]| hit([u * 240., v * 160.]))),
                expected
            );
        }
    }
}

#[cfg(feature = "sdl")]
#[test]
fn dispatch_requires_exact_dense_slots_and_live_byte_ranges() {
    use pipit_sdl::{BufferRange, ComputeBinding, ComputeDispatch, Resource, graphics::pshd};
    let layout = |count| {
        pshd::Layout::new(
            pshd::Stage::Compute,
            [1; 3],
            (0..count)
                .map(|slot| pshd::Binding {
                    kind: pshd::Kind::ReadBuffer,
                    slot,
                    bytes: 16,
                })
                .collect(),
        )
    };
    let binding = |slot| ComputeBinding {
        slot,
        resource: Resource::ReadBuffer(BufferRange {
            buffer: slot,
            capacity: 16,
            bytes: 16,
            offset: 0,
        }),
    };
    let all = (0..8).map(binding).collect::<Vec<_>>();
    assert!(layout(9).is_err());
    // A native kernel may have no storage at all. Limits are per resource kind.
    for n in 0..=8 {
        let abi = layout(n as u32).unwrap();
        let valid = |bindings: &[ComputeBinding<'_>]| {
            ComputeDispatch {
                groups: [1; 3],
                bindings,
            }
            .validate(&abi)
            .is_ok()
        };
        assert!(valid(&all[..n]));
        for i in 0..n {
            let mut bad = all[..n].to_vec();
            for (offset, bytes) in [(0, 0), (0, 15), (16, 16), (u32::MAX, 16)] {
                bad[i].resource = Resource::ReadBuffer(BufferRange {
                    buffer: i as u32,
                    capacity: 16,
                    offset,
                    bytes,
                });
                assert!(!valid(&bad));
            }
            bad[i] = binding(9);
            assert!(!valid(&bad));
            bad.remove(i);
            assert!(!valid(&bad));
        }
        if n < 8 {
            assert!(!valid(&all[..=n]));
        }
    }
}
