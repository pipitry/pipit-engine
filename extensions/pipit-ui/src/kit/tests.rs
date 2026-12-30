use crate::dom::{ApproximateTextMeasurer, Document, Key, PseudoState, Viewport};
use crate::kit::{
    Button, ButtonProps, ButtonVariant, CONTRACT, DEFAULT_THEME, DEFAULT_THEME_SHEET,
    FocusDirection, Modal, ModalProps, ScrollAxis, ScrollList, ScrollListProps, Slider,
    SliderProps, TabItem, Tabs, TabsOrientation, TabsProps, ThemeContractError, ThemePack,
    VirtualList, VirtualListMetrics, spatial_navigate, validate_theme_pack,
};

fn update_doc(doc: &mut Document) {
    let mut m = ApproximateTextMeasurer;
    doc.update(0, Viewport::default(), &mut m);
}

#[test]
fn theme_pack_contract_validates_default_and_detects_missing_tokens() {
    for css in [
        crate::kit::DEFAULT_THEME.css.replace(":root", ".dark:root"),
        format!(
            "{} :root {{ --kit-bg:12px !important; }}",
            crate::kit::DEFAULT_THEME.css
        ),
    ] {
        let parsed = pipit_css::parse_stylesheet(&css, "wrong.css").unwrap();
        assert!(
            matches!(crate::kit::validate_stylesheet("wrong.css", &parsed), Err(ThemeContractError::MissingTokens { missing, .. }) if missing.contains(&"--kit-bg"))
        );
    }
    let sheet = validate_theme_pack(&DEFAULT_THEME).expect("DEFAULT_THEME satisfies CONTRACT");
    assert!(!sheet.rules.is_empty());
    assert!(CONTRACT.len() >= 20);

    let incomplete = ThemePack::new(
        "incomplete.css",
        ":root { --kit-bg: #000000; --kit-ink: #ffffff; }",
    );
    let err = validate_theme_pack(&incomplete).expect_err("incomplete theme must fail");
    match err {
        ThemeContractError::MissingTokens { theme, missing } => {
            assert_eq!(theme, "incomplete.css");
            assert!(missing.contains(&"--kit-accent"));
            assert!(missing.contains(&"--kit-font-display"));
            assert!(missing.contains(&"--kit-duration-fast"));
        }
        other => panic!("expected MissingTokens, got {other:?}"),
    }
}

#[test]
fn transformed_navigation_and_backdrop_use_painted_geometry() {
    let mut doc = Document::new();
    let root = doc.root();
    doc.add_css("nav", "button { position:absolute;width:50px;height:50px; } #first {transform:translateX(150px);} .kit-modal-backdrop {position:absolute;width:500px;height:300px;} .kit-modal-dialog {width:100px;height:100px;transform:translateX(200px);}").unwrap();
    let first = doc.create_element(root, "button");
    doc.set_id(first, Some("first"));
    let second = doc.create_element(root, "button");
    update_doc(&mut doc);
    doc.set_focus_node(Some(first), true);
    assert_eq!(
        spatial_navigate(&mut doc, FocusDirection::Left),
        Some(second)
    );
    let mut modal = Modal::mount(
        &mut doc,
        root,
        &ModalProps {
            open: true,
            ..Default::default()
        },
    );
    update_doc(&mut doc);
    assert!(!Modal::handle_backdrop_click(
        &mut doc, &mut modal, 250., 50.
    ));
    assert!(Modal::handle_backdrop_click(&mut doc, &mut modal, 50., 50.));
}

#[test]
fn button_variants_icon_disabled_and_patch_work() {
    let mut doc = Document::new();
    doc.attach_static_sheet(&DEFAULT_THEME_SHEET);
    let root = doc.root();
    let mut btn = Button::mount(
        &mut doc,
        root,
        &ButtonProps {
            id: Some("save-btn"),
            label: "Save",
            icon: Some("ui/icons/save"),
            variant: ButtonVariant::Primary,
            disabled: false,
            extra_class: Some("wide"),
        },
    );
    assert!(btn.icon_node.is_some());
    assert_eq!(doc.text(btn.label_node), "Save");
    assert!(
        doc.node(btn.root)
            .unwrap()
            .classes
            .contains(&"kit-button--primary".to_owned())
    );

    Button::patch(
        &mut doc,
        &mut btn,
        &ButtonProps {
            id: Some("delete-btn"),
            label: "Delete",
            icon: None,
            variant: ButtonVariant::Danger,
            disabled: true,
            extra_class: None,
        },
    );
    assert!(btn.icon_node.is_none());
    assert_eq!(doc.text(btn.label_node), "Delete");
    assert!(
        doc.node(btn.root)
            .unwrap()
            .pseudo
            .contains(PseudoState::DISABLED)
    );
    assert!(
        doc.node(btn.root)
            .unwrap()
            .classes
            .contains(&"kit-button--danger".to_owned())
    );
}

#[test]
fn modal_traps_focus_and_closes_on_escape_restoring_focus() {
    let mut doc = Document::new();
    doc.attach_static_sheet(&DEFAULT_THEME_SHEET);
    let root = doc.root();
    let bg_btn = Button::mount(
        &mut doc,
        root,
        &ButtonProps {
            label: "Background",
            ..Default::default()
        },
    );
    let mut modal = Modal::mount(
        &mut doc,
        root,
        &ModalProps {
            id: Some("confirm"),
            title: "Confirm",
            open: false,
            close_on_escape: true,
            close_on_backdrop: true,
        },
    );
    let modal_btn = Button::mount(
        &mut doc,
        Modal::body(&modal),
        &ButtonProps {
            label: "OK",
            ..Default::default()
        },
    );
    update_doc(&mut doc);
    doc.set_focus_node(Some(bg_btn.root), true);
    assert_eq!(doc.focused_node(), Some(bg_btn.root));

    // Open modal -> traps focus inside modal.
    Modal::patch(
        &mut doc,
        &mut modal,
        &ModalProps {
            id: Some("confirm"),
            title: "Confirm",
            open: true,
            close_on_escape: true,
            close_on_backdrop: true,
        },
    );
    update_doc(&mut doc);
    assert_eq!(doc.modal_root(), Some(modal.backdrop));
    assert_eq!(doc.focused_node(), Some(modal_btn.root));

    // Escape closes modal and restores previous focus.
    assert!(Modal::handle_key(&mut doc, &mut modal, Key::Escape));
    assert!(!modal.open);
    assert_eq!(doc.modal_root(), None);
    assert_eq!(doc.focused_node(), Some(bg_btn.root));
}

#[test]
fn slider_supports_pointer_drag_keyboard_steps_and_finite_clamping() {
    let mut doc = Document::new();
    doc.attach_static_sheet(&DEFAULT_THEME_SHEET);
    doc.add_css(
        "s.css",
        "div.host { position: absolute; left: 100px; top: 50px; width: 200px; height: 40px; }",
    )
    .unwrap();
    let host = doc.create_element(doc.root(), "div");
    doc.set_class(host, "host", true);
    let mut slider = Slider::mount(
        &mut doc,
        host,
        &SliderProps {
            id: Some("vol"),
            min: 0.0,
            max: 1.0,
            step: 0.05,
            value: f32::NAN,
            disabled: false,
        },
    );
    assert_eq!(slider.value, 0.0, "NaN input must sanitize to min");
    update_doc(&mut doc);

    doc.set_inline_style(host, "transform", "translateX(250px)");
    update_doc(&mut doc);
    let v = Slider::on_pointer_down(&mut doc, &mut slider, 450.0, 66.0).expect("hit slider");
    doc.set_inline_style(host, "transform", "translateX(0px)");
    update_doc(&mut doc);
    assert!((v - 0.5).abs() < 1e-2, "v={v}");
    assert!(slider.is_dragging());
    assert!(
        doc.node(slider.root)
            .unwrap()
            .classes
            .iter()
            .any(|c| c == "is-dragging"),
        "is-dragging class must be added while dragging"
    );

    // Drag beyond right edge -> clamped to max 1.0
    let v2 = Slider::on_pointer_move(&mut doc, &mut slider, 999.0, 66.0).expect("moved");
    assert_eq!(v2, 1.0);
    // NaN pointer move ignored safely
    assert_eq!(
        Slider::on_pointer_move(&mut doc, &mut slider, f32::NAN, 66.0),
        None
    );
    Slider::on_pointer_up(&mut doc, &mut slider);
    assert!(!slider.is_dragging());
    assert!(
        !doc.node(slider.root)
            .unwrap()
            .classes
            .iter()
            .any(|c| c == "is-dragging"),
        "on_pointer_up must clear is-dragging class"
    );

    // cancel_drag and disabling mid-drag also clear is-dragging
    assert!(Slider::on_pointer_down(&mut doc, &mut slider, 150.0, 66.0).is_some());
    assert!(
        doc.node(slider.root)
            .unwrap()
            .classes
            .iter()
            .any(|c| c == "is-dragging")
    );
    Slider::cancel_drag(&mut doc, &mut slider);
    assert!(!slider.is_dragging());
    assert!(
        !doc.node(slider.root)
            .unwrap()
            .classes
            .iter()
            .any(|c| c == "is-dragging")
    );

    assert!(Slider::on_pointer_down(&mut doc, &mut slider, 290.0, 66.0).is_some());
    Slider::patch(
        &mut doc,
        &mut slider,
        &SliderProps {
            id: Some("vol"),
            min: 0.0,
            max: 1.0,
            step: 0.05,
            value: 1.0,
            disabled: true,
        },
    );
    assert!(!slider.is_dragging());
    assert!(
        !doc.node(slider.root)
            .unwrap()
            .classes
            .iter()
            .any(|c| c == "is-dragging")
    );
    Slider::patch(
        &mut doc,
        &mut slider,
        &SliderProps {
            id: Some("vol"),
            min: 0.0,
            max: 1.0,
            step: 0.05,
            value: 1.0,
            disabled: false,
        },
    );

    // Keyboard fine-tuning
    let v3 = Slider::on_key_down(&mut doc, &mut slider, Key::ArrowLeft, false).expect("left");
    assert!((v3 - 0.95).abs() < 1e-4);
    let v4 = Slider::on_key_down(&mut doc, &mut slider, Key::Home, false).expect("home");
    assert_eq!(v4, 0.0);
    let v5 = Slider::on_key_down(&mut doc, &mut slider, Key::End, false).expect("end");
    assert_eq!(v5, 1.0);
}

#[test]
fn tabs_support_controlled_activation_and_arrow_home_end_skipping_disabled() {
    let mut doc = Document::new();
    doc.attach_static_sheet(&DEFAULT_THEME_SHEET);
    let items = [
        TabItem {
            id: "game",
            label: "Game",
            disabled: false,
        },
        TabItem {
            id: "controls",
            label: "Controls",
            disabled: true,
        },
        TabItem {
            id: "audio",
            label: "Audio",
            disabled: false,
        },
        TabItem {
            id: "about",
            label: "About",
            disabled: false,
        },
    ];
    let root = doc.root();
    let mut tabs = Tabs::mount(
        &mut doc,
        root,
        &TabsProps {
            id: Some("settings-tabs"),
            items: &items,
            active: "game",
            orientation: TabsOrientation::Horizontal,
        },
    );
    update_doc(&mut doc);

    // ArrowRight from "game" skips disabled "controls" -> "audio"
    let next = Tabs::on_key_down(&mut doc, &mut tabs, Key::ArrowRight);
    assert_eq!(next.as_deref(), Some("audio"));
    assert_eq!(doc.focused_node(), tabs.tab_node("audio"));

    // End jumps to "about", Home jumps back to "game"
    assert_eq!(
        Tabs::on_key_down(&mut doc, &mut tabs, Key::End).as_deref(),
        Some("about")
    );
    assert_eq!(
        Tabs::on_key_down(&mut doc, &mut tabs, Key::Home).as_deref(),
        Some("game")
    );
}

#[test]
fn scroll_list_handles_wheel_drag_clamping_and_scrollbar_metrics() {
    let mut doc = Document::new();
    doc.attach_static_sheet(&DEFAULT_THEME_SHEET);
    doc.add_css(
        "sc.css",
        ".kit-scroll-root { width: 300px; height: 200px; }
         .row { height: 50px; flex-shrink: 0; }",
    )
    .unwrap();
    let root = doc.root();
    let mut list = ScrollList::mount(
        &mut doc,
        root,
        &ScrollListProps {
            id: Some("roster"),
            axis: ScrollAxis::Vertical,
            show_scrollbar: true,
        },
    );
    for i in 0..10 {
        let row = doc.create_element(list.content_slot(), "div");
        doc.set_class(row, "row", true);
        doc.set_text(row, &format!("Row {i}"));
    }
    update_doc(&mut doc);

    let m0 = ScrollList::metrics(&doc, &list);
    assert!(m0.scrollable);
    assert_eq!(m0.viewport_extent, 200.0);
    assert_eq!(m0.content_extent, 500.0);
    assert_eq!(m0.max_scroll, 300.0);
    assert!(m0.thumb_extent > 0.0 && m0.thumb_extent < 200.0);

    // Wheel scroll down & clamp at max
    assert!(ScrollList::on_wheel(&mut doc, &mut list, 120.0));
    assert_eq!(doc.scroll_offset(list.viewport)[1], 120.0);
    assert!(ScrollList::on_wheel(&mut doc, &mut list, 999.0));
    assert_eq!(doc.scroll_offset(list.viewport)[1], 300.0);
    doc.set_scroll_offset(list.viewport, [0., 130.]);
    assert!(ScrollList::on_wheel(&mut doc, &mut list, 10.));
    assert_eq!(doc.scroll_offset(list.viewport)[1], 140.);
    doc.set_scroll_offset(list.viewport, [0., 250.]);

    // Touch/pointer drag back toward top
    assert!(ScrollList::on_pointer_down(&doc, &mut list, 100.0, 50.0));
    assert!(ScrollList::on_pointer_move(
        &mut doc, &mut list, 100.0, 150.0
    ));
    assert!(list.drag_moved());
    assert_eq!(doc.scroll_offset(list.viewport)[1], 150.0);
    ScrollList::on_pointer_up(&mut list);
}

#[test]
fn virtual_list_windows_10000_items_with_bounded_dom_nodes_and_stable_reuse() {
    let mut doc = Document::new();
    let root = doc.root();
    let mut vlist = VirtualList::mount::<usize>(&mut doc, root, Some("licenses"));

    let sync_items = |doc: &mut Document, vlist: &mut crate::kit::VirtualListState<usize>| {
        VirtualList::sync(
            doc,
            vlist,
            VirtualListMetrics {
                total_count: 10_000,
                item_height: 40.0,
                viewport_height: 200.0,
                overscan: 2,
            },
            |doc, parent, idx| {
                let row = doc.create_element(parent, "div");
                doc.set_inline_style(row, "height", "40px");
                doc.set_inline_style(row, "flex-shrink", "0");
                doc.set_text(row, &format!("Item {idx}"));
                (row, idx)
            },
            |_doc, _idx, _node, _state| {},
        )
    };
    doc.set_inline_style(vlist.viewport, "height", "200px");
    let r0 = sync_items(&mut doc, &mut vlist);
    assert_eq!(r0.total_height_px, 400_000.0);
    assert_eq!(r0.start, 0);
    assert_eq!(r0.end, 7); // 5 visible + 2 overscan
    assert_eq!(vlist.mounted_count(), 7);
    let reused_node_5 = vlist.get(5).unwrap().0;
    update_doc(&mut doc);
    doc.set_scroll_offset(vlist.viewport, [0., 100.]);
    assert_eq!(sync_items(&mut doc, &mut vlist).clamped_scroll_px, 100.);
    doc.set_scroll_offset(vlist.viewport, [0., 120.]);
    let variable = VirtualList::sync_variable(
        &mut doc,
        &mut vlist,
        &[40.; 20],
        200.,
        2,
        |doc, p, i| (doc.create_element(p, "div"), i),
        |_, _, _, _| {},
    );
    assert_eq!((variable.start, variable.clamped_scroll_px), (1, 120.));

    // Scroll down by 160px (4 rows) before first layout -> deferred clamp preserves 160px after update!
    VirtualList::set_scroll_offset(&mut doc, &mut vlist, 160.0);
    let r1 = sync_items(&mut doc, &mut vlist);
    assert_eq!(r1.start, 2);
    assert_eq!(r1.end, 11);
    assert_eq!(vlist.mounted_count(), 9);
    assert_eq!(vlist.get(5).unwrap().0, reused_node_5);
    assert_eq!(r1.top_spacer_px, 80.0);
    update_doc(&mut doc);
    assert_eq!(
        doc.scroll_offset(vlist.viewport)[1],
        160.0,
        "deferred scroll clamp must keep non-zero VirtualList offset in sync with first visible item"
    );

    // Variable height calculation handles expanded rows and all-zero height arrays accurately.
    let heights = vec![40.0, 40.0, 240.0, 40.0, 40.0, 40.0];
    let rv = VirtualList::compute_variable_range(&heights, 100.0, 120.0, 1);
    assert_eq!(rv.total_height_px, 440.0);
    assert!(rv.start <= 2 && rv.end >= 3);

    let zeros = vec![0.0, 0.0, 0.0, 0.0];
    let rz = VirtualList::compute_variable_range(&zeros, 0.0, 200.0, 0);
    assert_eq!(rz.start, 0, "all-zero heights at scroll=0 must start at 0");
    assert_eq!(rz.clamped_scroll_px, 0.0);
}

#[test]
fn spatial_focus_navigation_moves_in_2d_respects_modal_and_scrolls_into_view() {
    let mut doc = Document::new();
    doc.add_css(
        "nav.css",
        r#"
        div { width: 100%; height: 100%; }
        .grid { position: absolute; left: 0px; top: 0px; width: 400px; height: 120px; overflow-y: scroll; display: flex; flex-direction: column; }
        .row { display: flex; flex-direction: row; gap: 20px; height: 60px; flex-shrink: 0; }
        button { width: 120px; height: 50px; flex-shrink: 0; }
        "#,
    )
    .unwrap();
    let grid = doc.create_element(doc.root(), "div");
    doc.set_class(grid, "grid", true);
    let mut btns = Vec::new();
    for r in 0..4 {
        let row = doc.create_element(grid, "div");
        doc.set_class(row, "row", true);
        for c in 0..2 {
            let b = doc.create_element(row, "button");
            doc.set_text(b, &format!("B{r}_{c}"));
            btns.push(b);
        }
    }
    update_doc(&mut doc);

    // Focus top-left (0,0)
    doc.set_focus_node(Some(btns[0]), true);
    assert_eq!(
        spatial_navigate(&mut doc, FocusDirection::Right),
        Some(btns[1])
    );
    assert!(
        doc.node(btns[1])
            .unwrap()
            .pseudo
            .contains(PseudoState::FOCUS_VISIBLE)
    );
    assert_eq!(
        spatial_navigate(&mut doc, FocusDirection::Down),
        Some(btns[3])
    );
    assert_eq!(
        spatial_navigate(&mut doc, FocusDirection::Left),
        Some(btns[2])
    );
    assert_eq!(
        spatial_navigate(&mut doc, FocusDirection::Up),
        Some(btns[0])
    );

    // Navigating down past the 120px viewport scrolls the container to bring row 3 into view.
    assert_eq!(
        spatial_navigate(&mut doc, FocusDirection::Down),
        Some(btns[2])
    );
    assert_eq!(
        spatial_navigate(&mut doc, FocusDirection::Down),
        Some(btns[4])
    );
    assert_eq!(
        spatial_navigate(&mut doc, FocusDirection::Down),
        Some(btns[6])
    );
    assert!(
        doc.scroll_offset(grid)[1] > 0.0,
        "spatial navigation must scroll focused target into view"
    );
}
