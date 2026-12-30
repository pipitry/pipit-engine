use super::*;
use pipit_ui::{FontBook, Image, Texture, dom::CustomSlotId, surface::Rect};

#[test]
fn rem_and_safe_area_drive_layout_hit_testing_and_canvas_projection() {
    let mut d = Document::new();
    d.add_css(
        "rem",
        "button, canvas {position:absolute; left:0px; width:6rem; height:1rem;}
        canvas {top:calc(1rem + env(safe-area-inset-top));}",
    )
    .unwrap();
    let button = d.create_element(d.root(), "button");
    d.set_on_click(button, 'a');
    let slot = d.create_element(d.root(), "canvas");
    d.set_custom_slot(slot, Some(CustomSlotId("world".into())));
    let mut s = surface(d);
    let safe = pipit_ui::dom::SafeAreaInsets {
        top: 7.,
        ..Default::default()
    };
    s.set_viewport([10, 0], [400, 240], 2., 1.).unwrap();
    let defaults = s.viewport().unwrap().logical;
    assert_eq!(defaults.rem_px, 16.);
    assert_eq!(defaults.safe_area, Default::default());
    let invalid = pipit_ui::dom::SafeAreaInsets {
        left: f32::INFINITY,
        ..safe
    };
    assert!(
        s.set_viewport_with_metrics([10, 0], [400, 240], 2., 1., 20., invalid)
            .is_err()
    );
    for bad in [0., -1., f32::NAN, f32::INFINITY] {
        assert!(
            s.set_viewport_with_metrics([10, 0], [400, 240], 2., 1., bad, safe)
                .is_err()
        );
        assert!(s.viewport().is_none());
    }
    s.set_viewport_with_metrics([10, 0], [400, 240], 2., 1., 20., safe)
        .unwrap();
    let mut stack = Stack::new();
    let id = stack.insert(s);
    let p = [230., 10.];
    stack.advance(0, &[mouse(Down, p), mouse(Up, p)]).unwrap();
    assert_eq!(doc(&stack, id).layout_box(button).width, 120.);
    assert_eq!(take(&mut stack, id), ['a']);
    let prepared = stack.prepare_frame().unwrap();
    let world = prepared.slots().get("world").unwrap();
    assert_eq!(world.logical_rect, Rect([0., 27., 120., 20.]));
    assert_eq!(world.physical_rect, Rect([0., 54., 240., 40.]));
}

#[test]
fn atlas_regions_require_strict_bounds_and_representable_uv_spans() {
    let mut d = Document::new();
    d.add_css(
        "tiles",
        r#"section {width:32px;height:32px;background-image:url("skin");}"#,
    )
    .unwrap();
    d.create_element(d.root(), "section");
    let mut stack = Stack::new();
    let id = stack.insert(surface(d));
    let image = Image {
        id: 7,
        size: [64, 64],
    };
    let tiny = f32::from_bits(79 << 23); // Even f64 rounds 64 + 2^-48 back to 64.
    for r in [
        [tiny, 0., 64., 1.],
        [0., tiny, 1., 64.],
        [64., 0., 0.000001, 1.],
        [0., 64., 1., 0.000001],
        [63., 0., 1.000001, 1.],
        [0., 63., 1., 1.000001],
        [32., 0., 0.000001, 1.],
        [0., 32., 1., 0.000001],
    ] {
        stack
            .get_mut(id)
            .unwrap()
            .register_image("skin", image, Some(Rect(r)));
        assert!(
            matches!(stack.prepare_frame(), Err(Error::InvalidImage(_))),
            "{r:?}"
        );
    }
    stack
        .get_mut(id)
        .unwrap()
        .register_image("skin", image, Some(Rect([63., 63., 1., 1.])));
    assert_eq!(draw_order(&mut stack), [id]);
}

fn slice_uvs(slice: &str, size: [u32; 2], region: Rect, [w, h]: [f32; 2]) -> Vec<[f32; 4]> {
    let mut d = Document::new();
    d.add_css(
        "slice",
        &format!(
            r#"section {{ width:{w}px; height:{h}px;
            border-image-source:url("skin"); border-image-slice:{slice} fill; }}"#
        ),
    )
    .unwrap();
    d.create_element(d.root(), "section");
    let mut s = surface(d);
    s.register_image("skin", Image { id: 7, size }, Some(region));
    let mut stack = Stack::new();
    stack.insert(s);
    let mut uvs = Vec::new();
    stack
        .prepare_frame()
        .unwrap()
        .draw::<()>(|draw| {
            uvs.extend(draw.frame.instances.iter().map(|q| q.uv));
            Ok(())
        })
        .unwrap();
    uvs
}

#[test]
fn nine_slice_skips_empty_source_bands_but_keeps_valid_neighbors() {
    for (slice, count) in [
        ("4", 9),
        ("8", 4),
        ("10", 4),
        ("4 10", 6),
        ("7.9999995", 4), // A positive middle band rounds away at UV 0.375.
    ] {
        let uvs = slice_uvs(slice, [64, 64], Rect([16.; 4]), [32.; 2]);
        assert_eq!(uvs.len(), count, "{slice}");
        for uv @ [u, v, right, bottom] in uvs {
            assert!(0.25 <= u && u < right && right <= 0.5, "{slice}: {uv:?}");
            assert!(0.25 <= v && v < bottom && bottom <= 0.5, "{slice}: {uv:?}");
        }
    }
}

#[test]
fn nine_slice_full_edges_use_exact_parent_endpoints() {
    for (slice, size, region) in [
        ("1 0 1 5", [9, 8], [3., 0., 5., 8.]),
        ("1 5 1 0", [9, 8], [3., 0., 5., 8.]),
        ("5 1 0 1", [8, 9], [0., 3., 8., 5.]),
        ("0 1 5 1", [8, 9], [0., 3., 8., 5.]),
    ] {
        let [x, y, w, h] = region;
        let uvs = slice_uvs(slice, size, Rect(region), [w, h]);
        assert_eq!(uvs.len(), 3, "{size:?}: {slice}");
        let [tw, th] = size.map(|n| n as f32);
        for [u0, v0, u1, v1] in uvs {
            assert!(x / tw <= u0 && u0 < u1 && u1 <= (x + w) / tw);
            assert!(y / th <= v0 && v0 < v1 && v1 <= (y + h) / th);
            if x > 0. {
                assert_eq!([u0, u1], [x / tw, (x + w) / tw]);
            } else {
                assert_eq!([v0, v1], [y / th, (y + h) / th]);
            }
        }
    }
}

#[test]
fn offset_viewport_converts_both_directions_and_hit_bounds_are_half_open() {
    let mut s = buttons();
    s.set_viewport([32, 16], [125, 100], 2., 0.625).unwrap();
    assert_eq!(s.viewport().unwrap().logical.width, 100.);
    assert_eq!(s.physical_to_logical([107., 41.]), Some([60., 20.]));
    assert_eq!(
        s.window_logical_to_logical([53.5, 20.5], 2.),
        Some([60., 20.])
    );
    assert_eq!(s.logical_to_physical([60., 20.]), Some([107., 41.]));
    assert_eq!(s.window_logical_to_logical(A, 0.), None);
    assert_eq!(s.logical_to_physical([f32::NAN, 0.]), None);
    let mut stack = Stack::new();
    let id = stack.insert(s);
    for p in [[32., 16.], [107., 41.], [157., 41.], [31., 20.]] {
        stack.advance(0, &[mouse(Down, p), mouse(Up, p)]).unwrap();
    }
    assert_eq!(take(&mut stack, id), ['a', 'b']);
    stack
        .get_mut(id)
        .unwrap()
        .set_viewport([32, 16], [125, 100], 2., 1.)
        .unwrap();
    stack
        .advance(1, &[mouse(Down, [107., 41.]), mouse(Up, [107., 41.])])
        .unwrap();
    assert_eq!(take(&mut stack, id), ['a']);
}

fn canvas() -> (UiSurface<Face>, NodeId) {
    let mut d = Document::new();
    d.add_css("stage", ":root {width:100%; height:100%;}
        section {position:absolute;left:10px;top:5px;transform:translateX(10px);width:60px;height:30px;overflow:hidden;}
        canvas {position:absolute;left:40px;top:10px;width:40px;height:30px; background-color:#fff;}
        #hidden {visibility:hidden;} #clipped {left:90px;} #transparent {opacity:0;}").unwrap();
    let wrap = d.create_element(d.root(), "section");
    for name in ["hidden", "clipped", "transparent"] {
        let node = d.create_element(wrap, "canvas");
        d.set_id(node, Some(name));
        d.set_custom_slot(node, Some(CustomSlotId(name.into())));
    }
    let slot = d.create_element(wrap, "canvas");
    d.set_custom_slot(slot, Some(CustomSlotId("world".into())));
    (surface(d), slot)
}

#[test]
fn first_frame_slots_match_batch_breaks_across_resize_and_scene_visibility() {
    let mut stack = Stack::new();
    let (mut s, node) = canvas();
    s.set_viewport([23, 45], [320, 240], 2., 1.).unwrap();
    let id = stack.insert(s.with_z_layer(-5).with_surface_order(11));
    for dpi in [2., 1.25] {
        stack
            .get_mut(id)
            .unwrap()
            .set_viewport([23, 45], [320, 240], dpi, 1.)
            .unwrap();
        assert!(stack.advance(1, &[]).unwrap().needs_redraw);
        let prepared = stack.prepare_frame().unwrap();
        let slots = prepared.slots();
        assert_eq!(slots.all().len(), 4);
        for name in ["hidden", "clipped", "transparent"] {
            assert!(slots.get(name).is_none());
            assert!(
                !slots
                    .get_for_surface(id, name)
                    .unwrap()
                    .is_effectively_visible()
            );
        }
        let slot = slots.get("world").unwrap();
        assert_eq!(
            (
                slot.surface,
                slot.z_layer,
                slot.surface_order,
                slot.paint_order
            ),
            (id, -5, 11, 3)
        );
        assert_eq!(slot.scale_factor, dpi);
        assert_eq!(slot.logical_rect, Rect([60., 15., 40., 30.]));
        assert_eq!(slot.logical_clip, Some(Rect([20., 5., 60., 30.])));
        assert_eq!(slot.effective_logical_rect(), Rect([60., 15., 20., 20.]));
        assert_eq!(
            slot.physical_rect,
            Rect([60., 15., 40., 30.].map(|n| n * dpi))
        );
        assert_eq!(
            slot.physical_clip,
            Some(Rect([20., 5., 60., 30.].map(|n| n * dpi)))
        );
        prepared
            .draw::<()>(|draw| {
                assert_eq!(draw.origin, [23, 45]);
                assert_eq!(draw.frame.slot_breaks.len(), 1);
                assert_eq!(draw.frame.slot_breaks[0].node, node);
                assert_eq!(draw.frame.slot_breaks[0].before_batch, 1);
                let p = draw
                    .frame
                    .physical_slots()
                    .find(|p| p.slot.node == node)
                    .unwrap();
                let g = draw.geometry(p).unwrap();
                assert_eq!((g.physical_rect, g.physical_clip), (p.rect, p.clip_rect));
                assert_eq!(
                    p.scissor,
                    if dpi == 2. {
                        [120, 30, 40, 40]
                    } else {
                        [75, 18, 25, 26]
                    }
                );
                Ok(())
            })
            .unwrap();
    }
    assert!(!stack.advance(2, &[]).unwrap().needs_redraw);
    // Mutate after input; the visibility consumer must see this very frame.
    stack.get_mut(id).unwrap().document_mut().remove_node(node);
    let frame = stack.prepare_frame().unwrap();
    assert_eq!(frame.slots().all().len(), 3);
    assert!(frame.slots().get_for_surface(id, "world").is_none());
}

#[test]
fn camera_lookup_and_paint_order_survive_deactivation_and_duplicate_names() {
    let mut stack = Stack::new();
    let (mut s, node) = canvas();
    s.set_camera(CameraTargetId(2));
    let d = s.document_mut();
    let duplicate = d.create_element(d.root(), "canvas");
    d.set_custom_slot(duplicate, Some(CustomSlotId("world".into())));
    let top = stack.insert(s.with_z_layer(5));
    let low = stack.insert(canvas().0);
    for enabled in [true, false, true] {
        stack.get_mut(top).unwrap().set_enabled(enabled);
        let frame = stack.prepare_frame().unwrap();
        let slots = frame.slots();
        assert_eq!(
            slots
                .get_for_camera(CameraTargetId(1), "world")
                .unwrap()
                .surface,
            low
        );
        assert_eq!(
            slots.get_for_camera(CameraTargetId(2), "world").is_some(),
            enabled
        );
        assert_eq!(
            slots.get("world").unwrap().surface,
            if enabled { top } else { low }
        );
        if enabled {
            assert_eq!(slots.get("world").unwrap().paint_order, 4);
            assert_eq!(slots.get_for_surface(top, "world").unwrap().paint_order, 3);
        }
        frame
            .draw::<()>(|draw| {
                if draw.surface == top {
                    assert!(
                        draw.frame
                            .slot_breaks
                            .iter()
                            .map(|b| b.node)
                            .eq([node, duplicate])
                    );
                    for p in draw.frame.physical_slots() {
                        assert_eq!(draw.geometry(p).unwrap().paint_order, p.slot.paint_order);
                    }
                }
                Ok(())
            })
            .unwrap();
    }
    stack.remove(top).unwrap();
    assert!(stack.advance(0, &[]).unwrap().needs_redraw);
    assert_eq!(stack.prepare_frame().unwrap().slots().all().len(), 4);
}

#[test]
fn image_registration_and_css_precedence_preserve_earlier_atlas_on_failure() {
    let mut stack = Stack::new();
    let mut text = Document::new();
    let label = text.create_element(text.root(), "span");
    text.set_text(label, "x");
    let first = stack.insert(surface(text));
    let mut d = Document::new();
    d.add_css(
        "tiles",
        r#"section {width:32px;height:32px;background-image:url("skin");}
        #override {--pipit-image-rect: 0 0 16 16;}"#,
    )
    .unwrap();
    d.create_element(d.root(), "section");
    let second = d.create_element(d.root(), "section");
    d.set_id(second, Some("override"));
    let last = stack.insert(surface(d));
    assert!(matches!(stack.prepare_frame(), Err(Error::MissingImage(_))));
    let image = Image {
        id: 7,
        size: [64, 64],
    };
    stack
        .get_mut(last)
        .unwrap()
        .register_image("skin", image, Some(Rect([50., 50., 16., 16.])));
    assert!(matches!(stack.prepare_frame(), Err(Error::InvalidImage(_))));
    for (rect, uv) in [
        (Some(Rect([16., 32., 32., 16.])), [0.25, 0.5, 0.75, 0.75]),
        (None, [0., 0., 1., 1.]),
    ] {
        let mut s = stack.get_mut(last).unwrap();
        s.register_image("skin", image, rect);
        assert_eq!(s.image("skin").unwrap().rect, rect);
        let _ = stack.prepare_frame().unwrap(); // Dropped before draw; no delta lost.
        stack
            .prepare_frame()
            .unwrap()
            .draw::<()>(|draw| {
                if draw.surface == first {
                    assert_eq!(draw.frame.uploads().len(), usize::from(rect.is_some()));
                } else {
                    assert_eq!(draw.frame.batches[0].texture, Texture::Image(7));
                    assert_eq!(draw.frame.instances[0].uv, uv);
                    assert_eq!(draw.frame.instances[1].uv, [0., 0., 0.25, 0.25]);
                }
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(
        stack.prepare_frame().unwrap().draw(|_| Err("submit")),
        Err("submit")
    );
    assert!(stack.advance(1, &[]).unwrap().needs_redraw);
    assert_eq!(draw_order(&mut stack), [first, last]);
    assert!(!stack.advance(2, &[]).unwrap().needs_redraw);
}

#[test]
fn fallback_sleeps_then_rebinding_and_replacement_remeasure_and_rasterize() {
    let mut d = Document::new();
    d.add_css(
        "fonts",
        "span {font-size:20px;font-family:Hud;font-weight:400;}",
    )
    .unwrap();
    let label = d.create_element(d.root(), "span");
    d.set_text(label, "xx");
    let mut fonts = FontBook::new(Face(4));
    let face = fonts.add(Face(6));
    let runtime = UiRuntime::with_fonts(d, fonts, [8, 8]).unwrap();
    let mut stack = Stack::new();
    let id = stack.insert(UiSurface::new(CameraTargetId(9), runtime));
    for value in [4, 6, 8] {
        assert!(stack.advance(0, &[]).unwrap().needs_redraw);
        stack
            .prepare_frame()
            .unwrap()
            .draw::<()>(|draw| {
                let f = draw.frame;
                assert_eq!(f.uploads()[0].rows().next().unwrap(), [value]);
                assert_eq!(
                    f.instances[1].rect[0] - f.instances[0].rect[0],
                    f32::from(value) * 2.
                );
                Ok(())
            })
            .unwrap();
        assert_eq!(stack.advance(1, &[]).unwrap(), Default::default());
        let mut s = stack.get_mut(id).unwrap();
        assert!(!s.needs_redraw());
        if value == 4 {
            s.register_font("hud", 400, &[face], None).unwrap();
        } else if value == 6 {
            s.set_enabled(false);
            s.replace_fonts(FontBook::new(Face(8)));
            s.set_enabled(true);
        }
    }
    assert_eq!(doc(&stack, id).layout_run_count(), 3);
}

#[cfg(feature = "hot-reload")]
#[test]
fn bad_css_persists_until_recovery_without_losing_last_good_slot() {
    let path = std::env::temp_dir().join(format!("surface-{}.css", std::process::id()));
    let write = |css| std::fs::write(&path, css).unwrap();
    write("canvas { width:40px; height:20px; }");
    let mut d = Document::new();
    d.add_css_from_file("live", &path).unwrap();
    let canvas = d.create_element(d.root(), "canvas");
    d.set_custom_slot(canvas, Some(CustomSlotId("live".into())));
    let mut stack = Stack::new();
    let id = stack.insert(surface(d));
    for (ms, width, broken) in [
        (0, 40., false),
        (250, 40., true),
        (500, 40., true),
        (750, 80., false),
    ] {
        if ms == 250 {
            write("canvas { unsupported-prop: 42px;");
        }
        if ms == 750 {
            write("canvas { width:80px; height:30px; }");
        }
        stack.advance(ms, &[]).unwrap();
        assert_eq!(
            stack.get(id).unwrap().last_hot_reload_error.is_some(),
            broken
        );
        assert_eq!(
            stack
                .prepare_frame()
                .unwrap()
                .slots()
                .get("live")
                .unwrap()
                .logical_rect
                .0[2],
            width
        );
    }
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "hot-reload")]
#[test]
fn css_reload_reflows_hit_geometry_before_input_in_the_polling_tick() {
    let file = std::env::temp_dir().join(format!("native-hit-{}.css", std::process::id()));
    let write = |width| {
        std::fs::write(
            &file,
            format!("button {{width:{width}px; height:30px; background-color:#fff;}}"),
        )
        .unwrap()
    };
    write(20);
    let mut d = Document::new();
    d.add_css_from_file("live", &file).unwrap();
    let button = d.create_element(d.root(), "button");
    d.set_on_click(button, 'x');
    let mut stack = Stack::new();
    let id = stack.insert(surface(d));
    let click = [mouse(Down, B), mouse(Up, B)];
    stack.advance(0, &click).unwrap();
    assert!(take(&mut stack, id).is_empty());
    let count = doc(&stack, id).layout_run_count();
    write(100);
    assert!(stack.advance(250, &click).unwrap().needs_redraw);
    std::fs::remove_file(file).unwrap();
    assert!(doc(&stack, id).layout_run_count() > count);
    assert_eq!(doc(&stack, id).layout_box(button).width, 100.);
    assert_eq!(take(&mut stack, id), ['x']);
}
