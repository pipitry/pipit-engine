use pipit_2d::native::*;

const TARGET: [u32; 2] = [1024, 768];
const VIEW: Rect = Rect {
    x: 64,
    y: 32,
    width: 800,
    height: 600,
};
const AREA: Area = Area {
    origin: [32., 16.],
    size: [400., 300.],
};
const CENTER: [f32; 2] = [10., -25.];

fn camera(load: LoadOp) -> Camera2d {
    Camera2d::new(TARGET, VIEW, AREA, CENTER, 2., load).unwrap()
}

fn near(actual: [f32; 2], expected: [f32; 2]) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!((a - b).abs() < 0.0001, "{actual:?} != {expected:?}");
    }
}

#[test]
fn logical_and_physical_coordinates_agree_with_clip_columns() {
    let clear = LoadOp::Clear([0.1, 0.2, 0.3, 1.]);
    let cam = camera(clear);
    assert_eq!(cam.load(), clear);
    assert_eq!(cam.scissor(), VIEW);
    assert_eq!(cam.screen_to_world(AREA.origin), Some([-90., 50.]));
    assert_eq!(cam.world_to_physical(CENTER), Some([464., 332.]));
    for screen in [
        [32., 16.],
        [232., 166.],
        [431.75, 315.25],
        [99.125, 125.625],
    ] {
        let pixel = screen.map(|x| x * 2.);
        let world = cam.screen_to_world(screen).unwrap();
        near(cam.world_to_screen(world).unwrap(), screen);
        near(cam.physical_to_world(pixel).unwrap(), world);
        near(cam.world_to_physical(world).unwrap(), pixel);
        let [x, y, _, w] = cam.projection();
        let clip = [world[0] * x[0] + w[0], world[1] * y[1] + w[1]];
        near(
            [64. + (1. + clip[0]) * 400., 32. + (1. - clip[1]) * 300.],
            pixel,
        );
    }
}

#[test]
fn excludes_far_edges_and_rejects_unrepresentable_cameras() {
    let cam = camera(LoadOp::Load);
    for point in [[31., 16.], [432., 26.], [32., 316.], [f32::NAN, 30.]] {
        assert!(cam.screen_to_world(point).is_none());
        assert!(cam.physical_to_world(point.map(|x| x * 2.)).is_none());
    }
    for point in [[110., 0.], [0., -100.], [-91., 0.], [0., f32::INFINITY]] {
        assert!(cam.world_to_screen(point).is_none());
        assert!(cam.world_to_physical(point).is_none());
    }
    let make = |area, center, zoom, load| Camera2d::new(TARGET, VIEW, area, center, zoom, load);
    for zoom in [0., -1., f32::NAN, f32::INFINITY, f32::MIN_POSITIVE] {
        assert!(make(AREA, CENTER, zoom, LoadOp::Load).is_none());
    }
    assert!(make(AREA, [f32::MAX, 1.], 1., LoadOp::Load).is_none());
    assert!(make(AREA, CENTER, 1., LoadOp::Clear([f32::NAN; 4])).is_none());
    for size in [[0., 10.], [10., -5.], [f32::INFINITY, 2.]] {
        assert!(make(Area { size, ..AREA }, CENTER, 1., LoadOp::Load).is_none());
    }
    assert!(VIEW.fits([16_384; 2]));
    assert!(!VIEW.fits([16_385; 2]));
    for bad in [
        Rect {
            x: u32::MAX,
            ..VIEW
        },
        Rect::full([100, 0]),
        Rect { y: 700, ..VIEW },
    ] {
        assert!(!bad.fits(TARGET));
        assert!(cam.with_scissor(bad).is_none());
    }
}

fn sprite(id: u32, layer: i32, z: f32, texture_slot: u32) -> Sprite2d {
    Sprite2d {
        layer,
        z,
        instance: QuadInstance {
            position: [id as f32, 0.],
            texture_slot,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn changing_blend_splits_runs_without_reuploading_instances() {
    use BlendMode::*;
    let modes = [Opaque, Straight, Premultiplied, Add, Subtract, Multiply];
    let mut sprites = [sprite(1, 0, 0., 7); 6];
    let mut batcher = Scene2dBatcher::default();
    let cam = camera(LoadOp::Load);
    assert_eq!(batcher.prepare(&cam, &sprites).unwrap().batches.len(), 1);
    for (sprite, mode) in sprites.iter_mut().zip(modes) {
        sprite.blend = mode;
    }
    let frame = batcher.prepare(&cam, &sprites).unwrap();
    assert!(frame.batches.iter().map(|b| b.blend).eq(modes));
    assert!(frame.upload().is_none());
}

#[test]
fn stable_depth_then_adjacent_texture_and_blend_runs() {
    let sprites = [
        sprite(1, 2, 0., 7),
        sprite(2, 1, 0.5, 3),
        sprite(3, 2, -0., 8),
        sprite(4, 2, 0., 7),
        sprite(5, 1, -0.5, 3),
        Sprite2d {
            blend: BlendMode::Opaque,
            ..sprite(6, 3, -2., 7)
        },
    ];
    let mut batcher = Scene2dBatcher::default();
    let frame = batcher.prepare(&camera(LoadOp::Load), &sprites).unwrap();
    let ids: Vec<_> = frame
        .instances
        .iter()
        .map(|i| i.position[0] as u32)
        .collect();
    assert_eq!(ids, [5, 2, 1, 3, 4, 6]);
    let runs: Vec<_> = frame
        .batches
        .iter()
        .map(|b| (b.first_instance, b.count, b.texture_slot))
        .collect();
    assert_eq!(
        runs,
        [(0, 2, 3), (2, 1, 7), (3, 1, 8), (4, 1, 7), (5, 1, 7)]
    );
    assert_eq!(frame.batches[4].blend, BlendMode::Opaque);
    assert_eq!(frame.upload().unwrap().len(), 6 * 80);
    for batch in frame.batches {
        let uniform = batch.uniform(&frame.camera);
        assert_eq!(uniform.first_instance, batch.first_instance);
        assert_eq!(uniform.projection, frame.camera.projection());
        assert_eq!(uniform.edge_width, 0.25);
    }
}

#[test]
fn clips_subviews_and_preserves_pass_when_all_sprites_disappear() {
    let clip = Rect {
        x: 100,
        y: 80,
        width: 200,
        height: 100,
    };
    let cam = camera(LoadOp::Clear([0.; 4])).with_scissor(clip).unwrap();
    let base = Sprite2d::default();
    let hidden = Sprite2d {
        scissor: Some(Rect::full([100, 80])),
        ..base
    };
    let sub = Rect { width: 250, ..VIEW };
    let small = Sprite2d {
        viewport: Some(sub),
        ..base
    };
    let cut = Sprite2d {
        scissor: Some(Rect::full([180, 160])),
        ..small
    };
    let sprites = [
        base,
        hidden,
        Sprite2d {
            scissor: Some(clip),
            ..base
        },
        small,
        cut,
    ];
    let mut cache = Scene2dBatcher::default();
    let frame = cache.prepare(&cam, &sprites).unwrap();
    assert_eq!(frame.instances.len(), 4);
    assert_eq!(frame.batches.len(), 3);
    let [first, middle, last] = frame.batches else {
        unreachable!()
    };
    assert_eq!(
        (first.count, first.viewport, first.scissor),
        (2, VIEW, clip)
    );
    assert_eq!((middle.viewport, middle.scissor), (sub, clip));
    assert_eq!(middle.uniform(&cam).edge_width, 0.8);
    assert_eq!(
        last.scissor,
        Rect {
            width: 80,
            height: 80,
            ..clip
        }
    );
    let empty = cache.prepare(&cam, &[hidden]).unwrap();
    assert!(empty.batches.is_empty() && empty.instances.is_empty());
    assert!(empty.upload().is_none());
    assert_eq!(empty.camera.load(), LoadOp::Clear([0.; 4]));
    assert!(cache.prepare(&cam, &[base]).unwrap().dirty);
}

#[test]
fn invalid_input_preserves_cache_and_pending_retry() {
    let cam = camera(LoadOp::Load);
    let sprite = Sprite2d::default();
    let mut cache = Scene2dBatcher::default();
    let prepare = |cache: &mut Scene2dBatcher, s| cache.prepare(&cam, &[sprite, s]).map(|_| ());
    prepare(&mut cache, sprite).unwrap();
    cache.invalidate_upload();
    let mut bad = sprite;
    bad.instance.color = [1., 1., 1., 0.5];
    assert_eq!(prepare(&mut cache, bad), Err(BatchError::InvalidSprite(1)));
    for region in [
        Rect::full([0, 20]),
        Rect {
            y: u32::MAX,
            ..VIEW
        },
    ] {
        bad = Sprite2d {
            scissor: Some(region),
            ..sprite
        };
        assert_eq!(prepare(&mut cache, bad), Err(BatchError::InvalidRegion(1)));
    }
    bad = Sprite2d {
        viewport: Some(Rect::full(TARGET)),
        ..sprite
    };
    assert_eq!(prepare(&mut cache, bad), Err(BatchError::InvalidRegion(1)));
    bad = Sprite2d {
        z: f32::NAN,
        ..sprite
    };
    assert_eq!(prepare(&mut cache, bad), Err(BatchError::InvalidSprite(1)));
    let retry = cache.prepare(&cam, &[sprite; 2]).unwrap();
    assert!(!retry.rebuilt && retry.dirty && retry.upload().is_some());
    let next = cache
        .prepare(&camera(LoadOp::Clear([1.; 4])), &[sprite; 2])
        .unwrap();
    assert!(next.rebuilt && !next.dirty);
}
