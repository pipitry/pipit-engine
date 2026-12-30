use super::support;
use pipit_ui::{
    FrameSegment, SegmentDamageTracker, SegmentDiff, UiRuntime, WorldTextLayout,
    css::{Affine2D, CssColor},
    dom::{Document, Viewport},
    segment_frame,
    text::{TextStyle, TtfHost, WorldText},
};

fn draw(layout: &WorldTextLayout, transform: Affine2D) -> WorldText<'_> {
    WorldText {
        layout,
        transform,
        color: CssColor::WHITE,
    }
}

#[test]
fn physical_grid_and_transparent_border_at_three_densities() {
    let host = TtfHost::new().unwrap();
    let Some(mut e) = support::world_emitter(&host, 2048) else {
        return;
    };
    let mut layout = WorldTextLayout::default();
    for scale in [1., 2., 3.] {
        let vp = Viewport {
            scale_factor: scale,
            ..Default::default()
        };
        let mut last = 0;
        for size in [12., 16., 24., 32., 72., 120.] {
            e.layout_world(
                &mut layout,
                "H",
                TextStyle {
                    size,
                    ..Default::default()
                },
                scale,
            )
            .unwrap();
            let tx = Affine2D::translation(7.31, 9.63);
            let f = e.emit_world(&[draw(&layout, tx)], vp.into()).unwrap();
            let q = f.instances[0];
            let [l, t, r, b] = q.uv.map(|v| (v * 2048.).round() as usize);
            let [x, y, w, h] = q.rect;
            let physical = [
                (x + tx.tx) * scale,
                (y + tx.ty) * scale,
                w * scale,
                h * scale,
            ];
            assert!(
                (w * scale - (r - l) as f32).abs() < 0.001
                    && (h * scale - (b - t) as f32).abs() < 0.001,
                "{size}px @{scale}x: {}x{} texels vs {physical:?}",
                r - l,
                b - t
            );
            assert!(physical.iter().all(|v| (v - v.round()).abs() < 0.001));
            assert!(b - t > last && (b - t) as f32 > size * scale * 0.5);
            last = b - t;
            let rows = f.atlas_pixels.as_chunks::<2048>().0[t..b].iter();
            let mut ink = false;
            for (i, row) in rows.enumerate() {
                assert_eq!((row[l], row[r - 1]), (0, 0));
                let visible = row[l..r].iter().any(|&p| p > 0);
                if i == 0 || i + 1 == b - t {
                    assert!(!visible);
                }
                ink |= visible;
            }
            assert!(ink);
            assert!(
                e.emit_world(&[draw(&layout, tx)], vp.into())
                    .unwrap()
                    .uploads()
                    .is_empty()
            );
        }
    }
}

#[test]
fn camera_scale_is_resolved_after_layout_and_bounded() {
    let host = TtfHost::new().unwrap();
    let Some(mut e) = support::world_emitter(&host, 1024) else {
        return;
    };
    let mut layout = WorldTextLayout::default();
    e.layout_world(&mut layout, "H", TextStyle::default(), 1.)
        .unwrap();
    let pose = |k| {
        Affine2D::translation(100., 100.)
            .concat(Affine2D::rotation_deg(37.))
            .concat(Affine2D::scale(k, k))
    };
    let surface = Viewport::default().into();
    let labels = [1., 3., 3.001, 4., 100., 200.].map(|k| draw(&layout, pose(k)));
    let f = e.emit_world(&labels, surface).unwrap();
    let [a, b, c, d, huge, max] = f.instances else {
        panic!("missing glyph")
    };
    assert_ne!(a.uv, b.uv);
    assert_eq!(b.uv, c.uv);
    assert_ne!(b.uv, d.uv);
    assert_eq!(huge.uv, max.uv);
    assert!(max.rect[3] * 200. > 1000.);
    for (q, k) in [(a, 1.), (b, 3.), (d, 4.)] {
        assert!((q.rect[3] * k - (q.uv[3] - q.uv[1]) * 1024.).abs() < 0.001);
    }
    assert!(e.emit_world(&labels, surface).unwrap().uploads().is_empty());
    assert_eq!(e.atlas().len(), 4);
}

fn label() -> (Document, pipit_ui::dom::NodeId) {
    let mut doc = Document::new();
    let id = doc.create_element(doc.root(), "span");
    doc.set_text(id, "H");
    (doc, id)
}

#[test]
fn stretched_target_and_rotated_dom_shadow_use_the_same_physical_key() {
    use pipit_ui::Surface;
    let host = TtfHost::new().unwrap();
    let Some(font) = support::scalable(&host, 26.) else {
        return;
    };
    let (mut doc, id) = label();
    doc.add_css("run", "span { width: 50px; height: 40px; font-size: 16px; transform: rotate(37deg) scale(2); text-shadow: 1px 2px 0 #000; }").unwrap();
    let mut ui = UiRuntime::new(doc, font, [256; 2]).unwrap();
    let f = ui.prepare_frame().unwrap();
    let &[shadow, ink] = f.instances else {
        panic!("shadow and ink")
    };
    assert_eq!(shadow.uv, ink.uv);
    assert_eq!(ink.effect[0], 0.);
    assert_eq!(shadow.rect[0] - ink.rect[0], 1.);
    let key = ui.text_layout(id).unwrap().glyphs[0].key;
    assert_eq!(key.px, 32);
    let (_, mut emitter) = ui.into_parts();
    let mut layout = WorldTextLayout::default();
    emitter
        .layout_world(&mut layout, "H", TextStyle::default(), 1.)
        .unwrap();
    let surface = Surface {
        logical: Viewport {
            width: 200.,
            height: 100.,
            ..Default::default()
        },
        physical: [400, 100],
    };
    let f = emitter
        .emit_world(&[draw(&layout, Affine2D::IDENTITY)], surface)
        .unwrap();
    assert_eq!(ink.uv, f.instances[0].uv);
    assert!(f.uploads().is_empty());
}

#[test]
fn changing_dom_size_invalidates_retained_ink_but_reuses_warm_sizes() {
    let host = TtfHost::new().unwrap();
    let Some(font) = support::scalable(&host, 26.) else {
        return;
    };
    let (doc, id) = label();
    let mut ui = UiRuntime::new(doc, font, [256; 2]).unwrap();
    let mut tracker = SegmentDamageTracker::default();
    for (i, size) in ["14px", "72px", "14px", "14px"].into_iter().enumerate() {
        ui.document_mut().set_inline_style(id, "font-size", size);
        ui.advance(i as u64, Viewport::default(), &[]);
        let f = ui.prepare_frame().unwrap();
        assert_eq!(f.uploads().is_empty(), i >= 2);
        let [FrameSegment::Ui(layer)] = &segment_frame(&f)[..] else {
            panic!("missing layer")
        };
        assert_eq!(tracker.diff(&f, layer) == SegmentDiff::Unchanged, i == 3);
    }
}
