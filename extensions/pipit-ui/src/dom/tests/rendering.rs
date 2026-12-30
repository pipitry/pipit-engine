use super::*;

#[test]
fn finite_none_animation_never_replays_on_unrelated_restyle_and_duration_change_restarts() {
    let mut doc = Document::new();
    doc.add_css(
        "replay.css",
        "@keyframes fade { from { opacity: 0.2; } to { opacity: 0.8; } }
         .box { width: 50px; height: 50px; opacity: 1; animation: fade 100ms linear none; }
         .box.other { color: #123456; }
         .box.slow { animation: fade 300ms linear none; }",
    )
    .unwrap();
    let el = doc.create_element(doc.root(), "div");
    doc.set_class(el, "box", true);

    let mut measurer = ApproximateTextMeasurer;
    let vp = Viewport::default();
    doc.update(0, vp, &mut measurer);
    doc.update(150, vp, &mut measurer);
    assert!((doc.computed_style(el).unwrap().opacity - 1.0).abs() < 1e-3);

    // Unrelated restyle after finite `none` animation settled must NOT replay it.
    doc.set_class(el, "other", true);
    let after_restyle = doc.update(200, vp, &mut measurer);
    assert_eq!(after_restyle.next_wake_ms, None);
    assert!((doc.computed_style(el).unwrap().opacity - 1.0).abs() < 1e-3);
    assert_settled_idle(&mut doc, 216, vp, &mut measurer);

    // Changing duration of same-named animation restarts it cleanly.
    doc.set_class(el, "slow", true);
    let restarted = doc.update(300, vp, &mut measurer);
    assert!(restarted.next_wake_ms.is_some());
    doc.update(450, vp, &mut measurer);
    let mid = doc.computed_style(el).unwrap().opacity;
    assert!(
        (mid - 0.5).abs() < 0.05,
        "expected ~0.5 mid-replay, got {mid}"
    );
}

#[test]
fn transform_animation_preserves_operation_order() {
    let mut doc = Document::new();
    doc.add_css(
        "tf_anim.css",
        "@keyframes spin_slide {
            from { transform: rotate(0deg) translateX(0px); }
            to { transform: rotate(90deg) translateX(100px); }
         }
         div { width: 200px; height: 40px; animation: spin_slide 100ms linear forwards; }",
    )
    .unwrap();
    let el = doc.create_element(doc.root(), "div");
    let mut measurer = ApproximateTextMeasurer;
    let vp = Viewport::default();
    doc.update(0, vp, &mut measurer);
    doc.update(100, vp, &mut measurer);

    let style = doc.computed_style(el).unwrap();
    assert!(!style.transform_animated);
    // Rotate 90deg THEN translateX(100px) moves center (100, 20) to (100, 120), NOT (200, 20)!
    let affine = style.resolve_transform_affine(0.0, 0.0, 200.0, 40.0, &vp.style_context());
    let (px, py) = affine.transform_point(100.0, 20.0);
    assert!((px - 100.0).abs() < 1.0, "px={px}");
    assert!((py - 120.0).abs() < 1.0, "py={py}");
}

#[test]
fn style_trace_reflects_live_animated_values_while_preserving_rule_provenance() {
    let (mut doc, _, kf) = doc_with_section_child(
        "@keyframes slide { from { opacity: 0.2; transform: translateX(0px); } to { opacity: 1.0; transform: translateX(100px); } }
         .card { width: 100px; height: 40px; opacity: 0.2; transition: opacity 200ms linear; }
         .card.hi { opacity: 1.0; }
         span { width: 100px; height: 40px; animation: slide 100ms linear forwards; }",
        "span",
    );
    let card = create_classed(&mut doc, None, "div", "card");
    let (mut measurer, vp) = (ApproximateTextMeasurer, Viewport::default());
    doc.update(0, vp, &mut measurer);

    // Mid-keyframes at 50ms: opacity ~0.600 and transform translateX(50px).
    doc.update(50, vp, &mut measurer);
    let kf_trace = doc.style_trace(kf).unwrap();
    assert_eq!(kf_trace.properties["opacity"].final_value, "0.600");
    assert_eq!(
        kf_trace.properties["transform"].final_value,
        "translateX(50px)"
    );
    assert_eq!(
        kf_trace.properties["transform"]
            .winner
            .as_ref()
            .unwrap()
            .selector,
        "span"
    );

    // Mid-transition on `.card.hi`: trace reflects live opacity ~0.600 AND keeps `.card.hi` winner.
    doc.set_class(card, "hi", true);
    doc.update(100, vp, &mut measurer);
    doc.update(200, vp, &mut measurer);
    let card_trace = doc.style_trace(card).unwrap();
    let op = &card_trace.properties["opacity"];
    assert_eq!(op.final_value, "0.600");
    assert_eq!(op.winner.as_ref().unwrap().selector, ".card.hi");
}

#[test]
fn static_text_sibling_reuses_taffy_layout_cache_on_unrelated_text_change() {
    use std::collections::HashMap;
    struct CountingMeasurer {
        counts: HashMap<crate::dom::NodeId, usize>,
    }
    impl crate::dom::TextMeasurer for CountingMeasurer {
        fn measure(
            &mut self,
            req: &crate::dom::TextMeasureRequest<'_>,
        ) -> crate::dom::TextMeasureResult {
            *self.counts.entry(req.node).or_insert(0) += 1;
            ApproximateTextMeasurer.measure(req)
        }
    }

    let mut doc = Document::new();
    doc.add_css(
        "cache.css",
        "div { display: flex; flex-direction: column; width: 400px; height: 200px; }
         .panel { display: flex; width: 200px; height: 40px; }
         span { font-size: 16px; }",
    )
    .unwrap();
    let static_panel = create_classed(&mut doc, None, "section", "panel");
    let static_label = doc.create_element(static_panel, "span");
    doc.set_text(static_label, "Static Title");
    let dyn_panel = create_classed(&mut doc, None, "section", "panel");
    let dyn_label = doc.create_element(dyn_panel, "span");
    doc.set_text(dyn_label, "Count: 1");

    let mut measurer = CountingMeasurer {
        counts: HashMap::new(),
    };
    let vp = Viewport::default();
    doc.update(0, vp, &mut measurer);
    let static_initial = *measurer.counts.get(&static_label).unwrap_or(&0);
    let dyn_initial = *measurer.counts.get(&dyn_label).unwrap_or(&0);
    assert!(static_initial > 0 && dyn_initial > 0);

    // Mutate only the dynamic sibling: static text sibling cache must be reused without re-measuring.
    doc.set_text(dyn_label, "Count: 2345");
    doc.update(16, vp, &mut measurer);
    assert_eq!(
        *measurer.counts.get(&static_label).unwrap_or(&0),
        static_initial,
        "static sibling text leaf should not be re-measured when only sibling changed"
    );
    assert!(
        *measurer.counts.get(&dyn_label).unwrap_or(&0) > dyn_initial,
        "dirty dynamic text leaf must be re-measured"
    );

    // Mutating the static text leaf itself still invalidates and re-measures it.
    doc.set_text(static_label, "Static Title Updated");
    doc.update(32, vp, &mut measurer);
    assert!(
        *measurer.counts.get(&static_label).unwrap_or(&0) > static_initial,
        "dirty static text leaf must re-measure after its own text changes"
    );
}

#[test]
fn canvas_slots_export_rect_clip_visibility_and_order_and_nine_slice_emits() {
    let mut doc = Document::new();
    doc.add_css(
        "slots.css",
        r#"
        div { width: 100%; height: 100%; display: flex; }
        .frame { position: absolute; left: 20px; top: 30px; width: 200px; height: 120px; overflow: hidden; border-image-source: url("ui/panel.png"); border-image-slice: 10 12 14 16 fill; --pipit-image-rect: 0 0 64 64; }
        .slot-a { position: absolute; left: 10px; top: 15px; width: 140px; height: 80px; }
        .slot-hidden { position: absolute; left: 0px; top: 0px; width: 50px; height: 50px; visibility: hidden; }
        "#,
    )
    .unwrap();
    let frame = create_classed(&mut doc, None, "section", "frame");
    for (cls, id) in [
        ("slot-a", "almanac-preview"),
        ("slot-hidden", "hidden-slot"),
    ] {
        let c = create_classed(&mut doc, Some(frame), "canvas", cls);
        doc.set_custom_slot(c, Some(crate::dom::CustomSlotId(id.into())));
    }
    doc.update(0, Viewport::default(), &mut ApproximateTextMeasurer);

    // border-image-source + border-image-slice emits DisplayCommand::NineSlice
    let nine_slice_cmd = doc
        .display_list()
        .commands
        .iter()
        .find(|cmd| matches!(cmd, crate::dom::DisplayCommand::NineSlice { .. }));
    assert!(
        matches!(
            nine_slice_cmd,
            Some(crate::dom::DisplayCommand::NineSlice { src, slice, image_rect: Some(_), .. })
                if src == "ui/panel.png" && slice.fill
        ),
        "expected NineSlice display command"
    );

    // Canvas slots exported with exact rect, ancestor clip rect, visibility, and paint order.
    assert_eq!(doc.canvas_slots().len(), 2);
    let slot_a = doc.canvas_slot("almanac-preview").expect("slot a");
    assert!(slot_a.visible);
    assert_eq!(slot_a.paint_order, 0);
    assert_eq!(
        (
            slot_a.rect.x,
            slot_a.rect.y,
            slot_a.rect.width,
            slot_a.rect.height
        ),
        (30.0, 45.0, 140.0, 80.0)
    );
    let clip = slot_a.clip_rect.expect("ancestor overflow:hidden clip");
    assert_eq!(
        (clip.x, clip.y, clip.width, clip.height),
        (20.0, 30.0, 200.0, 120.0)
    );
    assert_eq!(doc.canvas_slot_rect("almanac-preview"), Some(slot_a.rect));

    let slot_hidden = doc.canvas_slot("hidden-slot").expect("hidden slot");
    assert!(!slot_hidden.visible);
    assert_eq!(slot_hidden.paint_order, 1);
    assert_eq!(doc.canvas_slot_rect("hidden-slot"), None);
}

#[cfg(feature = "hot-reload")]
#[test]
fn hot_reload_applies_valid_edits_and_preserves_previous_sheet_on_syntax_error() {
    let path = std::env::temp_dir().join(format!("pipit_ui_hr_{}.css", std::process::id()));
    std::fs::write(
        &path,
        "div { width: 100%; height: 100%; }\nbutton { width: 120px; height: 40px; background-color: #112233; }",
    )
    .unwrap();

    let mut doc = Document::new();
    doc.add_css_from_file("live.css", &path).unwrap();
    let btn = doc.create_element(doc.root(), "button");
    let mut measurer = ApproximateTextMeasurer;
    doc.update(0, Viewport::default(), &mut measurer);
    let initial_layouts = doc.layout_run_count();
    let current_bg = |d: &Document| {
        d.computed_style(btn)
            .unwrap()
            .background_color
            .to_css_string()
    };
    assert_eq!(current_bg(&doc), "#112233");

    // 1. Valid edit: only visual color changes -> poll marks ONLY Dirty::STYLE, no Taffy relayout!
    std::fs::write(
        &path,
        "div { width: 100%; height: 100%; }\nbutton { width: 120px; height: 40px; background-color: #445566; }",
    )
    .unwrap();
    assert_eq!(doc.poll_hot_reload().unwrap(), 1);
    assert_eq!(doc.dirty_flags(), Dirty::STYLE);
    doc.update(16, Viewport::default(), &mut measurer);
    assert_eq!(doc.layout_run_count(), initial_layouts);
    assert_eq!(
        doc.computed_style(btn)
            .unwrap()
            .background_color
            .to_css_string(),
        "#445566"
    );
    assert!(doc.hot_reload_errors().is_empty());

    // 2. Broken mid-edit CSS: poll returns Err, records diagnostic, and preserves previous valid style.
    std::fs::write(&path, "button { float: left; invalid;;;").unwrap();
    let err = doc.poll_hot_reload().expect_err("syntax error reported");
    assert!(!err.to_string().is_empty());
    assert_eq!(doc.hot_reload_errors().len(), 1);
    // Subsequent poll with unchanged broken file returns Ok(0) (no repeated log spam) while keeping error.
    assert_eq!(doc.poll_hot_reload().unwrap(), 0);
    assert_eq!(
        doc.hot_reload_errors().len(),
        1,
        "unresolved error must persist until fixed"
    );
    doc.update(32, Viewport::default(), &mut measurer);
    assert_eq!(
        doc.computed_style(btn)
            .unwrap()
            .background_color
            .to_css_string(),
        "#445566",
        "previous valid stylesheet must be preserved on syntax error"
    );
    assert!(!doc.display_list().commands.is_empty());

    // 3. Recovery edit: fixing CSS restores hot-reload cleanly and clears errors.
    std::fs::write(
        &path,
        "div { width: 100%; height: 100%; }\nbutton { width: 120px; height: 40px; background-color: #778899; }",
    )
    .unwrap();
    assert_eq!(doc.poll_hot_reload().unwrap(), 1);
    assert!(doc.hot_reload_errors().is_empty());
    doc.update(48, Viewport::default(), &mut measurer);
    assert_eq!(
        doc.computed_style(btn)
            .unwrap()
            .background_color
            .to_css_string(),
        "#778899"
    );

    // 4. Static sheet mounted after disk file already changed must pick up disk edits on first poll.
    let static_path =
        std::env::temp_dir().join(format!("pipit_ui_hr_static_{}.css", std::process::id()));
    std::fs::write(
        &static_path,
        "div { width: 100%; height: 100%; }\nbutton { background-color: #abcdef; }",
    )
    .unwrap();
    let leaked_path: &'static str =
        Box::leak(static_path.to_string_lossy().into_owned().into_boxed_str());
    let static_sheet: &'static crate::dom::Sheet =
        Box::leak(Box::new(crate::dom::Sheet::from_static(
            "static_hr.css",
            "div { width: 100%; height: 100%; }\nbutton { background-color: #111111; }",
            Some(leaked_path),
        )));
    let mut doc2 = Document::new();
    doc2.attach_static_sheet(static_sheet);
    let btn2 = doc2.create_element(doc2.root(), "button");
    doc2.update(0, Viewport::default(), &mut measurer);
    assert_eq!(
        doc2.computed_style(btn2)
            .unwrap()
            .background_color
            .to_css_string(),
        "#111111"
    );
    assert_eq!(
        doc2.poll_hot_reload().unwrap(),
        1,
        "from_static_sheet must compare against applied source_css(), not disk"
    );
    doc2.update(16, Viewport::default(), &mut measurer);
    assert_eq!(
        doc2.computed_style(btn2)
            .unwrap()
            .background_color
            .to_css_string(),
        "#abcdef"
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&static_path);
}

#[test]
fn nine_slice_applies_only_to_border_image_source_and_canvas_slot_checks_opacity_and_clip() {
    let mut doc = Document::new();
    doc.add_css(
        "combo.css",
        r#"
        div { width: 100%; height: 100%; display: flex; }
        .combo { position: absolute; left: 0px; top: 0px; width: 200px; height: 100px; background-image: url("ui/bg.png"); border-image-source: url("ui/frame.png"); border-image-slice: 10 10 10 10 fill; }
        .zero-opacity { position: absolute; left: 0px; top: 120px; width: 100px; height: 100px; opacity: 0; }
        .clipped-host { position: absolute; left: 0px; top: 240px; width: 50px; height: 50px; overflow: hidden; }
        .offscreen-canvas { position: absolute; left: 200px; top: 200px; width: 40px; height: 40px; }
        .fill { width: 100%; height: 100%; }
        "#,
    )
    .unwrap();
    let add_slot = |doc: &mut Document, host_cls: &str, canvas_cls: &str, name: &str| {
        let host = create_classed(doc, None, "div", host_cls);
        let slot = create_classed(doc, Some(host), "canvas", canvas_cls);
        doc.set_custom_slot(slot, Some(crate::dom::CustomSlotId(name.into())));
    };
    let _combo = create_classed(&mut doc, None, "div", "combo");
    add_slot(&mut doc, "zero-opacity", "fill", "op-zero");
    add_slot(
        &mut doc,
        "clipped-host",
        "offscreen-canvas",
        "clipped-empty",
    );

    doc.update(0, Viewport::default(), &mut ApproximateTextMeasurer);

    let cmds = &doc.display_list().commands;
    let has_img = |target: &str| {
        cmds.iter()
            .any(|c| matches!(c, crate::dom::DisplayCommand::Image { src, .. } if src == target))
    };
    let has_nine = |target: &str| {
        cmds.iter().any(
            |c| matches!(c, crate::dom::DisplayCommand::NineSlice { src, .. } if src == target),
        )
    };
    assert!(
        has_img("ui/bg.png"),
        "background-image must emit plain Image even when border-image-slice is set"
    );
    assert!(
        has_nine("ui/frame.png"),
        "border-image-source must emit NineSlice"
    );
    assert!(
        !has_nine("ui/bg.png"),
        "nine_slice must never leak onto background-image"
    );

    for hidden_slot in ["op-zero", "clipped-empty"] {
        assert!(
            !doc.canvas_slot(hidden_slot).unwrap().visible,
            "slot {hidden_slot} must be marked invisible"
        );
        assert_eq!(doc.canvas_slot_rect(hidden_slot), None);
    }
}

#[test]
fn deferred_scroll_clamp_and_touch_drag_scroll_suppress_clicks_and_handle_cancel() {
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum RowAction {
        Clicked(usize),
    }
    let mut doc = Document::new();
    doc.add_css(
        "scroll.css",
        r#"
        div { width: 100%; height: 100%; }
        .scroller { position: absolute; left: 0px; top: 0px; width: 300px; height: 200px; overflow-y: scroll; display: flex; flex-direction: column; }
        .row { width: 100%; height: 80px; flex-shrink: 0; }
        "#,
    )
    .unwrap();
    let scroller = create_classed(&mut doc, None, "div", "scroller");
    for i in 0..8 {
        let btn = create_classed(&mut doc, Some(scroller), "button", "row");
        doc.set_on_click(btn, RowAction::Clicked(i));
    }

    // Set non-zero scroll BEFORE first layout: must NOT prematurely clamp to 0.0!
    doc.set_scroll_offset(scroller, [0.0, 140.0]);
    doc.update(0, Viewport::default(), &mut ApproximateTextMeasurer);
    assert_eq!(
        doc.scroll_offset(scroller)[1],
        140.0,
        "deferred scroll clamp must preserve valid pre-layout offset"
    );

    // Touch drag upward (finger moves from y=150 to y=70) scrolls downward by +80px and MUST NOT click.
    doc.dispatch_input(UiInputEvent::TouchStart { x: 100.0, y: 150.0 });
    doc.dispatch_input(UiInputEvent::TouchMove { x: 100.0, y: 120.0 });
    doc.dispatch_input(UiInputEvent::TouchMove { x: 100.0, y: 70.0 });
    doc.dispatch_input(UiInputEvent::TouchEnd { x: 100.0, y: 70.0 });
    doc.update(16, Viewport::default(), &mut ApproximateTextMeasurer);
    assert!(
        (doc.scroll_offset(scroller)[1] - 220.0).abs() < 1e-2,
        "touch drag must scroll container: got {}",
        doc.scroll_offset(scroller)[1]
    );
    assert!(
        doc.drain_actions::<RowAction>().is_empty(),
        "touch drag scroll must suppress PointerUp click"
    );

    // Touch cancel mid-drag must clean up state without emitting clicks.
    doc.dispatch_input(UiInputEvent::TouchStart { x: 100.0, y: 120.0 });
    doc.dispatch_input(UiInputEvent::TouchMove { x: 100.0, y: 90.0 });
    doc.dispatch_input(UiInputEvent::TouchCancel);
    assert!(!doc.is_touch_scrolling());
    assert!(!doc.has_active_touch());
    assert!(doc.drain_actions::<RowAction>().is_empty());

    // Normal short touch tap (< threshold) still triggers click cleanly.
    doc.dispatch_input(UiInputEvent::TouchStart { x: 100.0, y: 40.0 });
    doc.dispatch_input(UiInputEvent::TouchEnd { x: 100.0, y: 42.0 });
    assert_eq!(doc.drain_actions::<RowAction>().len(), 1);

    // Touch starting outside any interactive or scrollable node must NOT claim active touch.
    doc.dispatch_input(UiInputEvent::TouchStart { x: 600.0, y: 500.0 });
    assert!(
        !doc.has_active_touch(),
        "touch on non-interactive non-scrollable space must not claim touch ownership"
    );
    assert!(!doc.is_touch_scrolling());
}
