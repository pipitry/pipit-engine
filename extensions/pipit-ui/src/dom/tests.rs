use crate::dom::{
    ApproximateTextMeasurer, Dirty, Document, Key, KeyedList, LayoutWarningKind, PointerButton,
    REAP_NODES, UiInputEvent, Viewport,
};

#[test]
fn dangling_node_ids_and_deferred_reaping_are_safe() {
    let mut doc = Document::new();
    let root = doc.root();
    let container = doc.create_element(root, "section");
    let mut children = Vec::new();
    for _ in 0..(REAP_NODES + 20) {
        children.push(doc.create_element(container, "div"));
    }
    let victim = children[0];
    assert!(doc.contains(victim));

    doc.remove_node(container);
    assert!(!doc.contains(container));
    assert!(!doc.contains(victim));
    // Writes to removed NodeId are silently ignored; reads return safe defaults.
    doc.set_text(victim, "ignored");
    doc.set_class(victim, "active", true);
    assert_eq!(doc.text(victim), "");
    assert_eq!(doc.layout_box(victim).width, 0.0);
    assert!(doc.pending_reap_count() > REAP_NODES);

    let mut measurer = ApproximateTextMeasurer;
    let vp = Viewport::default();
    let frame1 = doc.update(0, vp, &mut measurer);
    assert!(frame1.needs_redraw);
    assert!(doc.pending_reap_count() > 0);
    assert!(frame1.next_wake_ms.is_some());

    let frame2 = doc.update(16, vp, &mut measurer);
    assert_eq!(doc.pending_reap_count(), 0);
    assert!(!frame2.needs_redraw);
    assert!(frame2.next_wake_ms.is_none());
}

#[test]
fn idle_frame_skips_restyle_and_layout_and_returns_needs_redraw_false() {
    let mut doc = Document::new();
    doc.add_css(
        "idle.css",
        "section { width: 100%; height: 100%; display: flex; justify-content: center; align-items: center; }
         button { width: 200px; height: 60px; background-color: #ffd665; }",
    )
    .unwrap();
    let section = doc.create_element(doc.root(), "section");
    let btn = doc.create_element(section, "button");
    doc.set_text(btn, "Start");

    let mut measurer = ApproximateTextMeasurer;
    let vp = Viewport::default();
    let first = doc.update(0, vp, &mut measurer);
    assert!(first.needs_redraw);
    assert_eq!(first.next_wake_ms, None);
    let layouts_after_first = doc.layout_run_count();
    let restyles_after_first = doc.restyle_run_count();

    let idle = doc.update(100, vp, &mut measurer);
    assert!(!idle.needs_redraw);
    assert_eq!(idle.next_wake_ms, None);
    assert_eq!(doc.layout_run_count(), layouts_after_first);
    assert_eq!(doc.restyle_run_count(), restyles_after_first);
}

#[test]
fn css_transition_and_pointer_click_emit_typed_actions_and_settle() {
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum MyAction {
        Play,
    }
    let mut doc = Document::new();
    doc.add_css(
        "btn.css",
        "div { width: 100%; height: 100%; }
         button { width: 200px; height: 60px; background-color: #102030; transition: background-color 100ms linear; }
         button:hover { background-color: #306090; }",
    )
    .unwrap();
    let btn = doc.create_element(doc.root(), "button");
    doc.set_id(btn, Some("play"));
    doc.set_on_click(btn, MyAction::Play);

    let mut measurer = ApproximateTextMeasurer;
    let vp = Viewport::default();
    doc.update(0, vp, &mut measurer);
    let b = doc.layout_box(btn);
    assert_eq!(b.width, 200.0);
    assert_eq!(b.height, 60.0);

    // Move pointer into button -> starts transition.
    assert!(doc.dispatch_input(UiInputEvent::PointerMove { x: 50.0, y: 30.0 }));
    let f1 = doc.update(100, vp, &mut measurer);
    assert!(f1.needs_redraw);
    assert!(f1.next_wake_ms.is_some());

    // Mid-transition at 150ms (50% progress).
    let f2 = doc.update(150, vp, &mut measurer);
    assert!(f2.needs_redraw);
    let mid_r = doc.computed_style(btn).unwrap().background_color.r;
    assert!(mid_r > (0x10 as f32 / 255.0) && mid_r < (0x30 as f32 / 255.0));

    // Settle after 250ms.
    let _ = doc.update(250, vp, &mut measurer);
    let settled = doc.update(300, vp, &mut measurer);
    assert!(!settled.needs_redraw);
    assert_eq!(settled.next_wake_ms, None);

    // Click emits typed action.
    doc.dispatch_input(UiInputEvent::PointerDown {
        x: 50.0,
        y: 30.0,
        button: PointerButton::Primary,
    });
    doc.dispatch_input(UiInputEvent::PointerUp {
        x: 50.0,
        y: 30.0,
        button: PointerButton::Primary,
    });
    assert_eq!(doc.drain_actions::<MyAction>(), vec![MyAction::Play]);

    // Keyboard Tab + Enter also activates.
    doc.dispatch_input(UiInputEvent::KeyDown {
        key: Key::Tab,
        shift: false,
    });
    doc.dispatch_input(UiInputEvent::KeyDown {
        key: Key::Enter,
        shift: false,
    });
    assert_eq!(doc.drain_actions::<MyAction>(), vec![MyAction::Play]);
}

#[test]
fn hot_reload_replaces_css_and_marks_only_style_dirty() {
    let mut doc = Document::new();
    let sheet_id = doc
        .add_css(
            "theme.css",
            "button { width: 120px; height: 40px; background-color: #ff0000; }",
        )
        .unwrap();
    let btn = doc.create_element(doc.root(), "button");
    let mut measurer = ApproximateTextMeasurer;
    let vp = Viewport::default();
    doc.update(0, vp, &mut measurer);
    assert_eq!(
        doc.computed_style(btn)
            .unwrap()
            .background_color
            .to_css_string(),
        "#ff0000"
    );

    let layout_before = doc.layout_run_count();
    doc.reload_sheet_from_source(
        sheet_id,
        "button { width: 120px; height: 40px; background-color: #00ff00; }",
    )
    .unwrap();
    assert_eq!(doc.dirty_flags(), Dirty::STYLE);

    let frame = doc.update(16, vp, &mut measurer);
    assert!(frame.needs_redraw);
    assert_eq!(
        doc.computed_style(btn)
            .unwrap()
            .background_color
            .to_css_string(),
        "#00ff00"
    );
    // Color-only hot-reload does not trigger a Taffy re-layout!
    assert_eq!(doc.layout_run_count(), layout_before);
}

#[test]
fn keyed_list_reuses_node_ids_and_observability_reports_trace_and_warnings() {
    let mut doc = Document::new();
    doc.add_css(
        "obs.css",
        "div { width: 400px; height: 200px; }
         button.overlap { position: absolute; left: 10px; top: 10px; width: 100px; height: 40px; background-color: #ffd665; }",
    )
    .unwrap();
    let list_root = doc.create_element(doc.root(), "div");
    let mut list: KeyedList<&'static str, crate::dom::NodeId> = KeyedList::default();
    list.reconcile(
        &mut doc,
        list_root,
        [("a", "Alpha"), ("b", "Beta")],
        |d, p, &label| {
            let n = d.create_element(p, "button");
            d.set_class(n, "overlap", true);
            d.set_text(n, label);
            (n, n)
        },
        |d, state, &label| d.set_text(*state, label),
    );
    let id_a = list.get(&"a").unwrap().0;
    list.reconcile(
        &mut doc,
        list_root,
        [("b", "Beta 2"), ("a", "Alpha 2")],
        |_, _, _| unreachable!(),
        |d, state, &label| d.set_text(*state, label),
    );
    assert_eq!(list.get(&"a").unwrap().0, id_a);
    assert_eq!(doc.text(id_a), "Alpha 2");

    let mut measurer = ApproximateTextMeasurer;
    doc.update(0, Viewport::default(), &mut measurer);

    let snap = doc.dom_snapshot();
    assert!(
        snap.warnings
            .iter()
            .any(|w| w.kind == LayoutWarningKind::OverlappingButtons)
    );

    let queried = doc.query_selector("button.overlap").unwrap();
    let trace = doc.style_trace(queried).unwrap();
    assert_eq!(trace.properties["background-color"].final_value, "#ffd665");
    assert_eq!(
        trace.properties["background-color"]
            .winner
            .as_ref()
            .unwrap()
            .source_file,
        "obs.css"
    );
}

fn doc_with_section_child(
    css: &str,
    child_tag: &str,
) -> (Document, crate::dom::NodeId, crate::dom::NodeId) {
    let mut doc = Document::new();
    doc.add_css("test.css", css).unwrap();
    let sec = doc.create_element(doc.root(), "section");
    let child = doc.create_element(sec, child_tag);
    let mut measurer = ApproximateTextMeasurer;
    doc.update(0, Viewport::default(), &mut measurer);
    (doc, sec, child)
}

#[test]
fn percentage_calc_resolves_against_containing_block_in_taffy() {
    let (doc, _, child) = doc_with_section_child(
        "section { width: 500px; height: 200px; display: flex; }
         div { width: calc(100% - 20px); height: clamp(40px, 50%, 120px); }",
        "div",
    );
    let b = doc.layout_box(child);
    assert!(
        (b.width - 480.0).abs() < 1.0,
        "expected 480, got {}",
        b.width
    );
    assert!(
        (b.height - 100.0).abs() < 1.0,
        "expected 100, got {}",
        b.height
    );
}

#[test]
fn transformed_element_hit_tests_in_transformed_coordinates() {
    let (doc, _, btn) = doc_with_section_child(
        "section { width: 400px; height: 400px; display: flex; }
         button { width: 100px; height: 40px; transform: translateX(150px); }",
        "button",
    );
    // Original box is [0..100, 0..40]; translated box is [150..250, 0..40].
    assert_ne!(doc.hit_tree().hit_test(50.0, 20.0), Some(btn));
    assert_eq!(doc.hit_tree().hit_test(200.0, 20.0), Some(btn));
}

fn create_classed(
    doc: &mut Document,
    parent: Option<crate::dom::NodeId>,
    tag: &str,
    class: &str,
) -> crate::dom::NodeId {
    let parent = parent.unwrap_or_else(|| doc.root());
    let id = doc.create_element(parent, tag);
    doc.set_class(id, class, true);
    id
}

fn assert_settled_idle(
    doc: &mut Document,
    now_ms: u64,
    vp: Viewport,
    measurer: &mut ApproximateTextMeasurer,
) {
    let idle = doc.update(now_ms, vp, measurer);
    assert!(!idle.needs_redraw);
    assert_eq!(idle.next_wake_ms, None);
}

#[test]
fn finite_none_restores_base_forwards_sleeps_and_transition_survives_unrelated_restyle() {
    let mut doc = Document::new();
    doc.add_css(
        "anim.css",
        "@keyframes fade { from { opacity: 0.2; } to { opacity: 0.9; } }
         .none { width: 50px; height: 50px; opacity: 1; animation: fade 100ms linear none; }
         .fwd { width: 50px; height: 50px; opacity: 0.1; animation: fade 100ms linear forwards; }
         .tr { width: 50px; height: 50px; opacity: 0.2; transition: opacity 200ms linear; }
         .tr.hi { opacity: 1.0; }
         .tr.extra { color: #ff0000; }",
    )
    .unwrap();
    let n_none = create_classed(&mut doc, None, "div", "none");
    let n_fwd = create_classed(&mut doc, None, "div", "fwd");
    let n_tr = create_classed(&mut doc, None, "div", "tr");

    let mut measurer = ApproximateTextMeasurer;
    let vp = Viewport::default();
    let f0 = doc.update(0, vp, &mut measurer);
    assert!(f0.needs_redraw);
    assert!(f0.next_wake_ms.is_some());

    // Mid-animation at 50ms.
    let _ = doc.update(50, vp, &mut measurer);
    assert!(doc.computed_style(n_none).unwrap().opacity < 0.95);

    // At 150ms both animations finish: `none` restores base 1.0, `fwd` locks 0.9.
    let f_end = doc.update(150, vp, &mut measurer);
    assert!(f_end.needs_redraw);
    assert_eq!(f_end.next_wake_ms, None);
    assert!((doc.computed_style(n_none).unwrap().opacity - 1.0).abs() < 1e-3);
    assert!((doc.computed_style(n_fwd).unwrap().opacity - 0.9).abs() < 1e-3);

    // Next frame MUST sleep (even with settled `forwards` animation!).
    assert_settled_idle(&mut doc, 200, vp, &mut measurer);

    // Start transition on n_tr at t=200ms -> reaches 0.6 at t=300ms.
    doc.set_class(n_tr, "hi", true);
    let _ = doc.update(200, vp, &mut measurer);
    let _ = doc.update(300, vp, &mut measurer);
    let mid_before = doc.computed_style(n_tr).unwrap().opacity;
    assert!((mid_before - 0.6).abs() < 0.05, "mid={mid_before}");

    // Trigger unrelated restyle on n_tr at t=300ms -> must NOT reset transition timer!
    doc.set_class(n_tr, "extra", true);
    let _ = doc.update(350, vp, &mut measurer);
    let mid_after = doc.computed_style(n_tr).unwrap().opacity;
    assert!(
        (mid_after - 0.8).abs() < 0.05,
        "transition was reset! mid_after={mid_after}"
    );
}

#[test]
fn keyed_list_preserves_static_siblings_and_deduplicates_duplicate_keys() {
    let mut doc = Document::new();
    let parent = doc.create_element(doc.root(), "div");
    let header = doc.create_element(parent, "h1");
    let anchor = doc.create_anchor(parent);
    let footer = doc.create_element(parent, "span");
    let mut list: KeyedList<&'static str, crate::dom::NodeId> = KeyedList::default();

    // Reconcile with duplicate key `"a"`: second `"a"` updates first in place, no extra node!
    list.reconcile_before(
        &mut doc,
        parent,
        Some(anchor),
        [("a", "First"), ("b", "Second"), ("a", "FirstUpdated")],
        |d, p, &lbl| {
            let n = d.create_element(p, "button");
            d.set_text(n, lbl);
            (n, n)
        },
        |d, s, &lbl| d.set_text(*s, lbl),
    );
    assert_eq!(list.len(), 2);
    let id_a = list.get(&"a").unwrap().0;
    let id_b = list.get(&"b").unwrap().0;
    assert_eq!(doc.text(id_a), "FirstUpdated");
    assert_eq!(
        doc.node(parent).unwrap().children.as_slice(),
        &[header, id_a, id_b, anchor, footer]
    );

    // Reorder preserves header before and footer after.
    list.reconcile_before(
        &mut doc,
        parent,
        Some(anchor),
        [("b", "B2"), ("a", "A2")],
        |_, _, _| unreachable!(),
        |d, s, &lbl| d.set_text(*s, lbl),
    );
    assert_eq!(
        doc.node(parent).unwrap().children.as_slice(),
        &[header, id_b, id_a, anchor, footer]
    );
}

#[test]
fn hidden_or_disabled_ancestors_and_modal_root_block_activation_and_trap_focus() {
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Act {
        Bg,
        Modal,
        Hidden,
    }
    let mut doc = Document::new();
    doc.add_css(
        "guard.css",
        ".hidden { display: none; } .invis { visibility: hidden; }",
    )
    .unwrap();
    let bg_btn = doc.create_element(doc.root(), "button");
    doc.set_on_click(bg_btn, Act::Bg);
    let hidden_parent = doc.create_element(doc.root(), "div");
    doc.set_class(hidden_parent, "hidden", true);
    let hidden_btn = doc.create_element(hidden_parent, "button");
    doc.set_on_click(hidden_btn, Act::Hidden);
    let dis_parent = doc.create_element(doc.root(), "div");
    doc.set_disabled(dis_parent, true);
    let dis_btn = doc.create_element(dis_parent, "button");
    doc.set_on_click(dis_btn, Act::Hidden);

    let mut measurer = ApproximateTextMeasurer;
    doc.update(0, Viewport::default(), &mut measurer);

    // Hidden & disabled-ancestor buttons cannot be activated.
    doc.activate_node(hidden_btn);
    doc.activate_node(dis_btn);
    assert!(doc.drain_actions::<Act>().is_empty());

    // Focus bg_btn, then mount a modal overlay.
    doc.dispatch_input(UiInputEvent::KeyDown {
        key: Key::Tab,
        shift: false,
    });
    assert_eq!(doc.focused_node(), Some(bg_btn));

    let modal = doc.create_element(doc.root(), "div");
    let modal_btn = doc.create_element(modal, "button");
    doc.set_on_click(modal_btn, Act::Modal);
    doc.update(16, Viewport::default(), &mut measurer);

    doc.set_modal_root(Some(modal));
    assert_eq!(doc.focused_node(), Some(modal_btn));

    // Tab and Escape stay trapped inside modal; activating bg_btn is blocked.
    doc.dispatch_input(UiInputEvent::KeyDown {
        key: Key::Tab,
        shift: false,
    });
    assert_eq!(doc.focused_node(), Some(modal_btn));
    doc.dispatch_input(UiInputEvent::KeyDown {
        key: Key::Escape,
        shift: false,
    });
    assert_eq!(doc.focused_node(), Some(modal_btn));
    doc.activate_node(bg_btn);
    assert!(doc.drain_actions::<Act>().is_empty());

    // Modal button activates normally.
    doc.dispatch_input(UiInputEvent::KeyDown {
        key: Key::Enter,
        shift: false,
    });
    assert_eq!(doc.drain_actions::<Act>(), vec![Act::Modal]);

    // Dismissing modal restores previous focus.
    doc.set_modal_root(None);
    assert_eq!(doc.focused_node(), Some(bg_btn));
}

#[test]
fn remove_node_clears_hover_pseudo_on_ancestors() {
    let (mut doc, sec, btn) = doc_with_section_child(
        "section { width: 200px; height: 100px; } button { width: 100px; height: 50px; }",
        "button",
    );
    doc.dispatch_input(UiInputEvent::PointerMove { x: 20.0, y: 20.0 });
    assert!(
        doc.node(sec)
            .unwrap()
            .pseudo
            .contains(crate::dom::PseudoState::HOVER)
    );
    doc.remove_node(btn);
    assert!(
        !doc.node(sec)
            .unwrap()
            .pseudo
            .contains(crate::dom::PseudoState::HOVER)
    );
}

#[test]
fn persistent_layout_cache_invalidates_ancestors_without_calc() {
    let mut doc = Document::new();
    doc.add_css(
        "nested.css",
        "section { display: flex; flex-direction: column; align-items: flex-start; }
         .outer { display: flex; flex-direction: column; align-items: flex-start; }
         .inner { display: flex; flex-direction: row; align-items: flex-start; }
         .leaf { width: 60px; height: 24px; }
         .leaf.wide { width: 180px; }
         .label { font-size: 16px; }
         .item { width: 90px; height: 30px; }",
    )
    .unwrap();
    let outer = create_classed(&mut doc, None, "div", "outer");
    let inner = create_classed(&mut doc, Some(outer), "div", "inner");
    let leaf = create_classed(&mut doc, Some(inner), "div", "leaf");
    let label = create_classed(&mut doc, Some(inner), "span", "label");
    doc.set_text(label, "Hi");

    let mut measurer = ApproximateTextMeasurer;
    let vp = Viewport::default();
    doc.update(0, vp, &mut measurer);
    assert_eq!(doc.layout_box(leaf).width, 60.0);
    let initial_label_w = doc.layout_box(label).width;
    let initial_outer_w = doc.layout_box(outer).width;

    // (a) Class toggle changing leaf width must propagate up through cached ancestors.
    doc.set_class(leaf, "wide", true);
    doc.update(16, vp, &mut measurer);
    assert_eq!(doc.layout_box(leaf).width, 180.0);
    assert!(
        doc.layout_box(outer).width >= initial_outer_w + 119.0,
        "outer did not expand: {} vs {}",
        doc.layout_box(outer).width,
        initial_outer_w
    );

    // (b) Deep set_text growing longer must invalidate ancestor caches.
    doc.set_text(label, "Much longer dynamic label text");
    doc.update(32, vp, &mut measurer);
    assert!(
        doc.layout_box(label).width > initial_label_w + 50.0,
        "label did not grow: {} vs {}",
        doc.layout_box(label).width,
        initial_label_w
    );

    // (c) Deep KeyedList mount must give new child non-zero layout box.
    let mut list: KeyedList<&'static str, crate::dom::NodeId> = KeyedList::default();
    list.reconcile(
        &mut doc,
        inner,
        [("k1", ())],
        |d, p, _| {
            let n = d.create_element(p, "div");
            d.set_class(n, "item", true);
            (n, n)
        },
        |_, _, _| {},
    );
    let mounted = list.get(&"k1").unwrap().0;
    doc.update(48, vp, &mut measurer);
    let mb = doc.layout_box(mounted);
    assert_eq!(mb.width, 90.0);
    assert_eq!(mb.height, 30.0);
}

mod interaction;
mod rendering;
