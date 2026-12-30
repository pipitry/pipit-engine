use pipit_ui::dom::{ApproximateTextMeasurer, Document, Viewport};
use pipit_ui::kit::{
    FocusDirection, SpatialNavConfig, spatial_navigate, spatial_navigate_with_config,
};

#[test]
fn direct_navigation_reveals_the_reflowed_focus_box_in_one_update() {
    let viewport = Viewport {
        width: 120.,
        height: 70.,
        ..Default::default()
    };
    for configured in [false, true] {
        let mut doc = Document::new();
        doc.add_css(
            "navigation",
            ":root { height: 100%; width: 100%; overflow-y: scroll; flex-direction: column; }
             button { height: 24px; width: 80px; flex-shrink: 0; }
             #next:focus { margin-top: 72px; }
             #next:focus-visible { height: 40px; }",
        )
        .unwrap();
        let root = doc.root();
        let first = doc.create_element(root, "button");
        let next = doc.create_element(root, "button");
        doc.set_id(next, Some("next"));
        doc.set_focus_node(Some(first), true);
        doc.update(10, viewport, &mut ApproximateTextMeasurer);
        assert_eq!(doc.layout_box(next).bottom(), 48.);
        let selected = if configured {
            spatial_navigate_with_config(
                &mut doc,
                FocusDirection::Down,
                SpatialNavConfig::default(),
            )
        } else {
            spatial_navigate(&mut doc, FocusDirection::Down)
        };
        assert_eq!(selected, Some(next));
        let layouts = doc.layout_run_count();
        doc.update(20, viewport, &mut ApproximateTextMeasurer);
        assert_eq!(doc.layout_run_count(), layouts + 1);
        assert_eq!(doc.focused_node(), Some(next));
        assert_eq!(doc.scroll_offset(root), [0., 66.]);
        let rect = doc.geometry(next).unwrap().visible_rect().unwrap();
        assert_eq!(
            [rect.x, rect.y, rect.width, rect.height],
            [0., 30., 80., 40.]
        );
        assert_eq!(doc.hit_tree().hit_test(10., 65.), Some(next));
        assert!(doc.dirty_flags().is_empty());
    }
}

#[test]
fn losing_focus_can_move_the_next_button_back_inside_without_scrolling() {
    let mut doc = Document::new();
    doc.add_css(
        "collapse",
        ":root { width: 100px; height: 60px; overflow: scroll; flex-direction: column; }
         button { height: 20px; flex-shrink: 0; } #first:focus { height: 90px; }",
    )
    .unwrap();
    let root = doc.root();
    let first = doc.create_element(root, "button");
    doc.set_id(first, Some("first"));
    let next = doc.create_element(root, "button");
    for _ in 0..5 {
        doc.create_element(root, "button");
    }
    doc.set_focus_node(Some(first), true);
    let update =
        |doc: &mut Document| doc.update(0, Viewport::default(), &mut ApproximateTextMeasurer);
    update(&mut doc);
    assert_eq!(doc.layout_box(next).y, 90.);
    assert_eq!(spatial_navigate(&mut doc, FocusDirection::Down), Some(next));
    update(&mut doc);
    assert_eq!(doc.scroll_offset(root), [0.; 2]);
    assert_eq!(doc.layout_box(next).y, 20.);
}
