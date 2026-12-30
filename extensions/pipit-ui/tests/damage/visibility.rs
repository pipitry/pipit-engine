use super::*;

fn cancelled(kind: Kind, width: f32) -> (UiInstance, Surface) {
    const X: f32 = 67_108_864.;
    let q = UiInstance {
        kind: kind as u32,
        rect: [X, 8., width, 32.],
        linear: [1., 0., 0., 1.],
        translation: [-X, 0.],
        clip_rect: [0., 0., 64., 64.],
        color: [1.; 4],
        ..Default::default()
    };
    let surface = Viewport {
        width: 64.,
        height: 64.,
        ..Default::default()
    }
    .into();
    assert_eq!((X + width) - X, 16.);
    (q, surface)
}

#[test]
fn cancellation_keeps_the_last_image_columns() {
    let (q, surface) = cancelled(Kind::Image, 13.);
    let r = instance_damage_rect(&q, surface).unwrap();
    assert!(inside(r, 0, 8) && inside(r, 15, 39), "{r:?}");
}

#[test]
fn cancellation_does_not_hide_the_background_beyond_the_panel() {
    let (q, surface) = cancelled(Kind::Panel, 19.);
    let r = OccluderMap::default().inner_rect(&q, surface);
    assert!(r.is_none_or(|[x, _, w, _]| x + w <= 16), "{r:?}");
}

#[test]
fn panel_aa_floor_must_fit_the_physical_inset() {
    let inner = |x: f32, y: f32, dpi: u32| {
        let surface = Viewport {
            width: 64.,
            height: 64.,
            scale_factor: dpi as f32,
            ..Default::default()
        };
        let q = UiInstance {
            kind: Kind::Panel as u32,
            rect: [0., 0., 64. / x, 64. / y.abs()],
            linear: [x, 0., 0., y],
            translation: [0., if y < 0. { 64. } else { 0. }],
            clip_rect: [0., 0., 64., 64.],
            color: [1.; 4],
            ..Default::default()
        };
        OccluderMap::default().inner_rect(&q, surface.into())
    };
    for dpi in 1..=3 {
        let size = 64 * dpi - 2;
        assert_eq!(inner(1., 1., dpi), Some([1, 1, size, size]));
    }
    assert_eq!(
        [inner(2_f32.powi(20), 1., 1), inner(2_f32.powi(26), 1., 1)],
        [None; 2]
    );
    assert_eq!(inner(1., -65_536., 2), None);
}

fn inside([l, t, w, h]: DamageRect, x: u32, y: u32) -> bool {
    (l..l + w).contains(&x) && (t..t + h).contains(&y)
}

#[test]
fn four_strips_and_the_cut_are_an_exact_partition() {
    let target = [4, 2, 20, 16];
    let cover = [9, 7, 8, 6];
    let visible = subtract_occluder(target, cover);
    assert_eq!(
        visible.strips,
        [[4, 2, 20, 5], [4, 13, 20, 5], [4, 7, 5, 6], [17, 7, 7, 6]]
    );
    assert_eq!(visible.occluded_ratio, 48. / 320.);
    for x in 0..30 {
        for y in 0..25 {
            let count = visible
                .strips
                .iter()
                .chain([&cover])
                .filter(|&&r| inside(r, x, y))
                .count();
            assert_eq!(count, usize::from(inside(target, x, y)));
        }
    }
}

#[test]
fn clipped_overlapping_degenerate_and_disjoint_occluders() {
    let target = [3, 4, 10, 9];
    let mut covers = vec![
        [0, 0, 6, 6],
        [5, 5, 4, 6],
        [5, 5, 4, 6],
        [10, 4, 0, 3],
        [13, 4, 4, 3],
        [6, 9, 30, 50],
    ];
    for n in 0..=covers.len() {
        let visible = compute_visible_strips(target, &covers[..n]);
        let mut hidden = 0;
        for x in 0..20 {
            for y in 0..18 {
                let occluded = covers[..n].iter().any(|&r| inside(r, x, y));
                hidden += usize::from(inside(target, x, y) && occluded);
                let count = visible.strips.iter().filter(|&&r| inside(r, x, y)).count();
                assert_eq!(count, usize::from(inside(target, x, y) && !occluded));
            }
        }
        assert_eq!(visible.occluded_ratio, hidden as f32 / 90.);
    }
    covers.push(target);
    assert_eq!(
        compute_visible_strips(target, &covers),
        VisibleStrips {
            strips: vec![],
            occluded_ratio: 1.
        }
    );
    assert_eq!(
        subtract_occluder([0; 4], target),
        VisibleStrips {
            strips: vec![],
            occluded_ratio: 0.
        }
    );
    let large = [0, 0, u32::MAX, u32::MAX];
    assert_eq!(subtract_occluder(large, large).occluded_ratio, 1.);
}

#[test]
fn only_provably_opaque_panel_interiors_hide_background_pixels() {
    let mut map = OccluderMap::default();
    let mut e = emitter();
    let l = list(vec![
        Cmd::Rect {
            rect: LayoutBox {
                x: 10.,
                y: 10.,
                width: 100.,
                height: 60.,
                ..Default::default()
            },
            color: CssColor::WHITE,
            radius: [5., 10., 2., 1.],
        },
        Cmd::PushOpacity(0.999),
        panel(120.),
        Cmd::PopOpacity,
        Cmd::PushTransform {
            matrix: [1., 0.000001, 0., 1., 0., 0.],
        },
        panel(140.),
        Cmd::PopTransform,
    ]);
    let s = Surface {
        physical: [400, 300],
        ..surface()
    };
    let f = e.emit(&l, s).unwrap();
    map.extend(&f, &ui(&f));
    assert_eq!(map.rects(), [[41, 61, 158, 118]]);
    assert_eq!(map.visible_strips([41, 61, 158, 118]).occluded_ratio, 1.);
    assert!(
        OccluderMap::new(0.99)
            .inner_rect(&f.instances[1], s)
            .is_some()
    );
    assert_eq!(
        OccluderMap::new(f32::NAN).inner_rect(&f.instances[1], s),
        None
    );
    map.clear();
    assert!(map.rects().is_empty());
    for kind in [
        Kind::Border,
        Kind::Gradient,
        Kind::Image,
        Kind::Shadow,
        Kind::Glyph,
    ] {
        let q = UiInstance {
            kind: kind as u32,
            ..f.instances[0]
        };
        assert_eq!(map.inner_rect(&q, s), None);
    }
    let mut q = f.instances[0];
    q.linear = [-1., 0., 0., 1.];
    q.translation = [120., 0.];
    q.clip_rect = [30.25, 30.25, 40., 10.];
    assert_eq!(map.inner_rect(&q, s), Some([61, 91, 79, 29]));
    q.color[3] = f32::NAN;
    assert!(map.inner_rect(&q, s).is_none());
}
