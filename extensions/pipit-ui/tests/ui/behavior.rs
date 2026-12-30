use super::{
    Document, Event, Stamp, UiRuntime, Viewport, apply_uploads, click, element, model, scene,
};
use pipit_ui::{
    Error,
    dom::{Key, PseudoState},
    kit::ScrollList,
};

fn key(key: Key) -> Event {
    Event::KeyDown { key, shift: false }
}

#[test]
fn focus_reflows_before_scroll_and_next_pointer_event() {
    for navigation in [Key::Tab, Key::ArrowDown] {
        let mut doc = Document::new();
        doc.add_css(
            "focus",
            ":root { width: 100px; height: 60px; overflow: scroll; flex-direction: column; }
             button { width: 100px; height: 20px; flex-shrink: 0; }
             #target:focus { margin-top: 64px; }
             #target:focus-visible { height: 36px; }",
        )
        .unwrap();
        let root = doc.root();
        doc.create_element(root, "button");
        let target = doc.create_element(root, "button");
        doc.set_id(target, Some("target"));
        let mut ui = model(doc, [2, 2]);
        let hover = Event::PointerMove { x: 10., y: 52. };
        ui.advance(
            0,
            Viewport::default(),
            &[key(Key::Tab), key(navigation), hover],
        );
        assert!(
            ui.document()
                .node(target)
                .unwrap()
                .pseudo
                .contains(PseudoState::HOVER)
        );
        assert_eq!(ui.document().focused_node(), Some(target));
        assert_eq!(ui.document().scroll_offset(root), [0., 60.]);
        assert_eq!(
            ui.document()
                .geometry(target)
                .unwrap()
                .visible_rect()
                .unwrap()
                .height,
            36.
        );
    }
}

fn button_rows(count: u8, css: &str) -> Document {
    let mut doc = Document::new();
    doc.add_css("rows", css).unwrap();
    for row in 0..count {
        let button = doc.create_element(doc.root(), "button");
        doc.set_on_click(button, row);
    }
    doc
}

fn failed_scale() -> Viewport {
    Viewport {
        scale_factor: 2.,
        ..Default::default()
    }
}

#[test]
fn scale_failure_cancels_pointer_and_touch_without_hits() {
    let [down, up] = click(12., 42.);
    let touch = Event::TouchStart { x: 12., y: 42. };
    for (start, release) in [
        (down, up),
        (down, Event::PointerLeave),
        (touch, Event::TouchCancel),
        (touch, Event::TouchEnd { x: 12., y: 42. }),
    ] {
        let doc = button_rows(
            8,
            "div { width:120px; height:60px; overflow:scroll; flex-direction:column; } button { width:100px; height:30px; flex-shrink:0; }",
        );
        let root = doc.root();
        let mut ui = UiRuntime::new(
            doc,
            Stamp {
                fail_scale: true,
                ..Default::default()
            },
            [2, 2],
        )
        .unwrap();
        let vp = Viewport::default();
        ui.advance(0, vp, &[start]);
        assert!(ui.document().active_node().is_some());
        ui.advance(1, failed_scale(), &[release, down]);
        assert_eq!(ui.document().active_node(), None);
        assert_eq!(ui.document().hovered_node(), None);
        assert!(matches!(
            ui.prepare_frame(),
            Err(Error::Text(super::Error::InvalidSize))
        ));
        ui.advance(2, vp, &[Event::TouchMove { x: 12., y: 12. }, up]);
        assert_eq!(ui.document().scroll_offset(root), [0., 0.]);
        assert!(ui.pop_action::<u8>().is_none());
        assert!(ui.prepare_frame().unwrap().dirty);
        ui.advance(3, vp, &[down, up]);
        assert_eq!(ui.pop_action::<u8>(), Some(1));
    }
}

#[test]
fn unpresented_scale_error_survives_a_successful_tick() {
    let mut ui = UiRuntime::new(
        Document::new(),
        Stamp {
            fail_scale: true,
            ..Default::default()
        },
        [2, 2],
    )
    .unwrap();
    ui.advance(0, failed_scale(), &[]);
    ui.advance(1, Viewport::default(), &[]);
    assert!(matches!(
        ui.prepare_frame(),
        Err(Error::Text(super::Error::InvalidSize))
    ));
    assert!(ui.prepare_frame().unwrap().dirty);
    assert!(!ui.prepare_frame().unwrap().dirty);
}

#[test]
fn clipped_edges_and_disjoint_nested_clips_cannot_activate_invisible_buttons() {
    let mut doc = button_rows(
        3,
        ":root { width: 100px; height: 60px; overflow: hidden; flex-direction: column; }
         button { width: 120px; height: 30px; flex-shrink: 0; background-color: #fff; }
         section { position: absolute; top: 120px; width: 100px; height: 20px; overflow: hidden; }",
    );
    let section = doc.create_element(doc.root(), "section");
    let hidden = doc.create_element(section, "button");
    doc.set_on_click(hidden, 3_u8);
    let mut ui = model(doc, [2, 2]);
    for (x, y) in [
        (0., 0.),
        (5., 60_f32.next_down()),
        (5., 60.),
        (100., 10.),
        (5., 120.),
    ] {
        ui.advance(0, Viewport::default(), &click(x, y));
    }
    assert_eq!(ui.document_mut().drain_actions::<u8>(), [0, 1]);
    assert!(
        ui.document()
            .geometry(hidden)
            .unwrap()
            .visible_rect()
            .is_none()
    );
    assert_eq!(ui.prepare_frame().unwrap().instances.len(), 2);
}

#[test]
fn skipped_wheel_retargets_click_then_touch_drag_cancels_it() {
    let doc = button_rows(
        8,
        "div { width: 120px; height: 60px; overflow: scroll; flex-direction: column; }
        button { width: 100px; height: 30px; flex-shrink: 0; }",
    );
    let root = doc.root();
    let mut ui = model(doc, [2, 2]);
    let vp = Viewport::default();
    let [down, up] = click(12., 12.);
    let wheel = Event::Wheel {
        x: 12.,
        y: 12.,
        delta_x: 0.,
        delta_y: -60.,
    };
    ui.advance(0, vp, &[wheel, down, up]);
    let start = Event::TouchStart { x: 12., y: 42. };
    let end = Event::TouchEnd { x: 12., y: 42. };
    ui.advance(
        1,
        vp,
        &[start, end, start, Event::TouchMove { x: 12., y: 12. }, end],
    );
    assert_eq!(ui.document().scroll_offset(root), [0., 90.]);
    assert_eq!(ui.document_mut().drain_actions::<u8>(), [2, 3]);
    assert_eq!(ui.rebuild_count(), 0);
    assert!(ui.prepare_frame().unwrap().dirty);
}

#[test]
fn spatial_arrows_use_geometry_not_tab_order_and_scale_reflows() {
    let mut doc = Document::new();
    doc.add_css(
        "nav",
        "div { width: 100%; height: 100%; }
        button { position: absolute; width: 24px; height: 24px; left: 0px; top: 0px; }
        #below { top: 50px; } #right { left: 50px; }",
    )
    .unwrap();
    for name in ["first", "below", "right"] {
        let btn = doc.create_element(doc.root(), "button");
        doc.set_id(btn, Some(name));
        doc.set_on_click(btn, name);
    }
    let mut ui = model(doc, [2, 2]);
    let mut vp = Viewport::default();
    ui.advance(
        0,
        vp,
        &[key(Key::Tab), key(Key::ArrowRight), key(Key::Space)],
    );
    let id = ui.document().focused_node().unwrap();
    assert!(
        ui.document()
            .node(id)
            .unwrap()
            .pseudo
            .contains(PseudoState::FOCUS_VISIBLE)
    );
    let runs = ui.document().layout_run_count();
    vp.scale_factor = 2.;
    ui.advance(
        1,
        vp,
        &[
            Event::KeyDown {
                key: Key::Tab,
                shift: true,
            },
            key(Key::Enter),
        ],
    );
    assert_eq!(ui.document().layout_run_count(), runs + 1);
    assert_eq!(
        ui.document_mut().drain_actions::<&str>(),
        ["right", "below"]
    );
}

#[test]
fn two_slots_thousand_rows_and_forced_lru_reuse() {
    let mut doc = Document::new();
    let root = doc.root();
    doc.add_css(
        "tiny",
        ":root { width: 100%; height: 100%; }
        .kit-scroll-root, .kit-scroll-viewport { height: 40px; width: 60px; }
        .kit-scroll-content { width: 100%; flex-direction: column; flex-shrink: 0; }
        span { height: 20px; width: 100%; flex-shrink: 0; font-size: 16px; }",
    )
    .unwrap();
    let list = ScrollList::mount(&mut doc, root, &Default::default());
    let ch = |i: u32| char::from_u32(0x4e00 + i).unwrap();
    for i in 0..1000 {
        element(
            &mut doc,
            list.content,
            "span",
            ch(i).encode_utf8(&mut [0; 4]),
        );
    }
    let font = Stamp::default();
    let calls = font.calls.clone();
    let mut ui = UiRuntime::new(doc, font, [4, 2]).unwrap();
    let mut mirror = [0; 8];
    let mut pinned = None;
    for (row, misses) in [(0, 2), (998, 4), (997, 5), (0, 7)] {
        ui.document_mut()
            .set_scroll_offset(list.viewport, [0., 20. * row as f32]);
        let frame = ui.prepare_frame().unwrap();
        assert_eq!(frame.instances.len(), 2);
        apply_uploads(&frame, &mut mirror);
        assert_eq!(ui.atlas().pixels(), mirror);
        assert_eq!(calls.get(), misses);
        assert_eq!(ui.atlas().len(), 2);
        assert!(ui.atlas().get(ch(row)).is_some());
        assert!(ui.atlas().get(ch(row + 1)).is_some());
        if row == 998 {
            pinned = ui.atlas().get(ch(row));
        }
        // 997 is a miss *before* 998, the LRU resident in the previous frame.
        if row == 997 {
            assert_eq!(ui.atlas().get(ch(998)), pinned);
        }
    }
}

#[test]
fn clipped_suffix_transparent_and_offscreen_runs_do_not_pin() {
    let mut doc = Document::new();
    doc.add_css(
        "clip",
        ":root { width: 100%; height: 100%; }
        section { width: 16px; height: 16px; overflow: hidden; transform: translateX(24px); }
        span { font-size: 16px; white-space: nowrap; width: 128px; height: 16px; }
        #gone { color: transparent; } #out { transform: translateY(300px); }",
    )
    .unwrap();
    let root = doc.root();
    let clip = doc.create_element(root, "section");
    element(&mut doc, clip, "span", "ABCD");
    for id in ["gone", "out"] {
        let label = element(&mut doc, root, "span", "EFGH");
        doc.set_id(label, Some(id));
    }
    let mut ui = model(doc, [4, 2]);
    ui.advance(0, scene::narrow(), &[]);
    let frame = ui.prepare_frame().unwrap();
    assert_eq!(frame.instances.len(), 2);
    assert_eq!(frame.batches[0].scissor, [48, 0, 32, 32]);
    assert_eq!(frame.instances[0].translation, [24., 0.]);
    assert!(ui.atlas().get('A').is_some() && ui.atlas().get('B').is_some());
}

#[test]
fn offscreen_layout_keeps_visible_nowrap_suffix_and_shadow_only() {
    let mut doc = Document::new();
    doc.add_css(
        "ink",
        ":root { width: 16px; height: 32px; overflow: hidden; flex-direction: column; }
         span { font-size: 16px; white-space: nowrap; width: 8px; height: 16px;
                transform: translateX(-16px); }
         #shade { text-shadow: 16px 0px 0px #f00; }",
    )
    .unwrap();
    let root = doc.root();
    element(&mut doc, root, "span", "ABCDE");
    let shade = element(&mut doc, root, "span", "F");
    doc.set_id(shade, Some("shade"));
    let mut ui = model(doc, [6, 2]);
    let frame = ui.prepare_frame().unwrap();
    assert_eq!(frame.instances.len(), 3);
    assert_eq!(frame.instances[2].color, [1., 0., 0., 1.]);
    for ch in "ABCDEF".chars() {
        assert_eq!(ui.atlas().get(ch).is_some(), "CDF".contains(ch));
    }
}

#[test]
fn failed_fill_retries_and_preserves_previous_dirty_rows() {
    let mut doc = Document::new();
    let root = doc.root();
    let label = element(&mut doc, root, "span", "A~B");
    let mut ui = model(doc, [2, 2]);
    for _ in 0..2 {
        assert!(matches!(
            ui.prepare_frame(),
            Err(Error::Text(pipit_ui::text::Error::Full))
        ));
        assert_eq!(ui.rebuild_count(), 0);
    }
    ui.document_mut().set_text(label, "A~");
    let ok = ui.prepare_frame().unwrap();
    assert_eq!(ok.instances.len(), 1);
    assert_eq!(ok.uploads()[0].rows().next().unwrap(), b"AA");
    assert!(!ui.prepare_frame().unwrap().dirty);
}

#[test]
fn animated_paint_wakes_without_layout_and_sleeps_after_settling() {
    let mut doc = Document::new();
    doc.add_css(
        "motion",
        "div { width: 50px; height: 50px; background-color: #000;
        transition: background-color 200ms linear; } div:hover { background-color: #fff; }",
    )
    .unwrap();
    let mut ui = model(doc, [2, 2]);
    let vp = scene::narrow();
    ui.advance(0, vp, &[]);
    let dark = ui.prepare_frame().unwrap().instances[0].color[0];
    let runs = ui.document().layout_run_count();
    let start = ui.advance(10, vp, &[Event::PointerMove { x: 12., y: 8. }]);
    assert!(start.next_wake_ms.is_some());
    ui.advance(110, vp, &[]);
    let mid = ui.prepare_frame().unwrap().instances[0].color[0];
    ui.advance(230, vp, &[]);
    let end = ui.prepare_frame().unwrap().instances[0].color[0];
    assert!(dark < mid && mid < end);
    assert_eq!(ui.document().layout_run_count(), runs);
    assert_eq!(ui.advance(260, vp, &[]), Default::default());
}

#[test]
fn fixed_label_changes_visible_uv_and_can_restore_dom_text() {
    let mut doc = Document::new();
    let root = doc.root();
    let node = element(&mut doc, root, "span", "1");
    let mut ui = model(doc, [4, 2]);
    let orig = ui.prepare_frame().unwrap().instances[0];
    assert!(ui.set_fixed_text(node, Some("8")));
    let changed = ui.prepare_frame().unwrap().instances[0];
    assert_ne!(orig.uv, changed.uv);
    assert_eq!(orig.rect, changed.rect);
    assert!(!ui.set_fixed_text(node, Some("8")));
    assert!(!ui.prepare_frame().unwrap().dirty);
    assert!(ui.set_fixed_text(node, None));
    assert_eq!(ui.prepare_frame().unwrap().instances, [orig]);
    assert_eq!(ui.document().text(node), "1");
}
