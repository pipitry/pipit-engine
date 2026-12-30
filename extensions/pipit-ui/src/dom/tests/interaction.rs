use super::doc_with_section_child;
use crate::dom::{
    ApproximateTextMeasurer, Dirty, DisplayCommand, Document, PointerButton, TextMeasureRequest,
    TextMeasureResult, TextMeasurer, UiInputEvent, Viewport,
};
use pipit_css::CssColor;

fn update(doc: &mut Document, time: u64) -> bool {
    doc.update(time, Viewport::default(), &mut ApproximateTextMeasurer)
        .needs_redraw
}

const OVER: UiInputEvent = UiInputEvent::PointerMove { x: 12., y: 12. };

#[test]
fn active_focus_and_border_colors_repaint_without_layout() {
    let (mut doc, _, b) = doc_with_section_child(
        "button { width: 80px; height: 40px; border: 2px solid #fff; }
         button:focus { border-color: #000; }
         button:focus-visible { opacity: 0.75; }
         button:hover:active { color: #000; box-shadow: 0 2px 3px #111; }",
        "button",
    );
    let rect = doc.layout_box(b);
    let layouts = doc.layout_run_count();
    for i in 0..3 {
        let t = 10 * i;
        assert!(doc.dispatch_input(UiInputEvent::PointerDown {
            x: 12.,
            y: 12.,
            button: PointerButton::Primary,
        }));
        assert!(!doc.dirty_flags().contains(Dirty::LAYOUT));
        assert!(update(&mut doc, t + 1));
        let style = doc.computed_style(b).unwrap();
        assert_eq!(style.border.left_color, CssColor::BLACK);
        assert_eq!(style.box_shadows.len(), 1);
        assert_eq!(style.color, CssColor::BLACK);
        assert!(doc.dispatch_input(UiInputEvent::PointerLeave));
        assert!(update(&mut doc, t + 2));
        assert!(doc.computed_style(b).unwrap().box_shadows.is_empty());
        doc.set_focus_node(Some(b), true);
        assert!(update(&mut doc, t + 3));
        assert_eq!(doc.computed_style(b).unwrap().opacity, 0.75);
        doc.set_focus_node(None, false);
        assert!(update(&mut doc, t + 4));
        assert_eq!(
            doc.computed_style(b).unwrap().border.left_color,
            CssColor::WHITE
        );
        assert_eq!(doc.layout_box(b), rect);
        assert_eq!(doc.layout_run_count(), layouts);
    }
}

#[test]
fn ancestor_only_predicate_tracks_class_sheet_and_viewport_mutations() {
    let mut doc = Document::new();
    let panel = doc.create_element(doc.root(), "section");
    let b = doc.create_element(panel, "button");
    let label = doc.create_text(b, "A");
    let sheet = doc
        .add_css(
            "parent",
            "button { width: 64px; height: 48px; }
        section.live:hover > button { width: 6rem; font-size: 22px; }",
        )
        .unwrap();
    update(&mut doc, 0);
    let mut layouts = doc.layout_run_count();
    assert!(doc.dispatch_input(OVER));
    assert!(!update(&mut doc, 1));
    doc.set_class(panel, "live", true);
    for i in 0..6 {
        let over = i % 2 == 0;
        if i > 0 {
            doc.dispatch_input(if over {
                OVER
            } else {
                UiInputEvent::PointerLeave
            });
        }
        assert!(update(&mut doc, i + 2));
        layouts += 1;
        assert_eq!(doc.layout_run_count(), layouts);
        assert_eq!(doc.layout_box(b).width, if over { 96. } else { 64. });
        assert_eq!(
            doc.computed_style(label).unwrap().font_size,
            if over { 22. } else { 16. }
        );
    }
    doc.dispatch_input(OVER);
    doc.update(
        10,
        Viewport {
            rem_px: 20.,
            ..Default::default()
        },
        &mut ApproximateTextMeasurer,
    );
    assert_eq!(doc.layout_box(b).width, 120.);
    doc.reload_sheet_from_source(
        sheet,
        "button { width: 60px; height: 44px; }
        section:checked button { width: 84px; }",
    )
    .unwrap();
    update(&mut doc, 11);
    assert_eq!(doc.layout_box(b).width, 60.);
    doc.set_checked(panel, true);
    update(&mut doc, 12);
    assert_eq!(doc.layout_box(b).width, 84.);
    doc.set_inline_style(b, "width", "75px");
    update(&mut doc, 13);
    doc.set_checked(panel, false);
    update(&mut doc, 14);
    assert_eq!(doc.layout_box(b).width, 75.);
}

#[test]
fn fixed_width_text_wrap_repositions_sibling_and_hit_tree() {
    let mut doc = Document::new();
    doc.add_css(
        "wrap",
        ":root { flex-direction: column; }
         span { width: 32px; font-size: 16px; line-height: 20px; }
         button { width: 32px; height: 20px; }",
    )
    .unwrap();
    let label = doc.create_element(doc.root(), "span");
    let sibling = doc.create_element(doc.root(), "button");
    for (time, text, height) in [(0, "AB", 20.), (1, "ABCDEFG", 60.), (2, "ABC", 20.)] {
        doc.set_text(label, text);
        assert!(update(&mut doc, time));
        assert_eq!(doc.layout_box(label).width, 32.);
        assert_eq!(doc.layout_box(label).height, height);
        assert_eq!(doc.layout_box(sibling).y, height);
        assert_eq!(doc.hit_tree().hit_test(10., height + 5.), Some(sibling));
        assert_eq!(
            doc.hit_tree().hit_test(10., 25.),
            Some(if height == 20. { sibling } else { label })
        );
    }
}

#[test]
fn equal_length_digits_do_not_imply_equal_intrinsic_sizes() {
    struct Proportional;
    impl TextMeasurer for Proportional {
        fn measure(&mut self, req: &TextMeasureRequest<'_>) -> TextMeasureResult {
            let width = if req.text == "888" { 44. } else { 24. };
            TextMeasureResult {
                width,
                height: req.font_size,
            }
        }
    }
    let mut doc = Document::new();
    let text = doc.create_text(doc.root(), "111");
    let sibling = doc.create_element(doc.root(), "span");
    for (i, (digits, x, runs)) in [
        ("111", 24., 1),
        ("112", 24., 1),
        ("888", 44., 2),
        ("111", 24., 3),
    ]
    .into_iter()
    .enumerate()
    {
        doc.set_text(text, digits);
        doc.update(i as u64, Viewport::default(), &mut Proportional);
        assert_eq!(doc.layout_box(sibling).x, x);
        assert_eq!(doc.layout_run_count(), runs);
    }
    doc.set_text(text, "222");
    doc.set_text(text, "333");
    doc.mark_layout_dirty();
    doc.update(4, Viewport::default(), &mut Proportional);
    assert_eq!(doc.layout_run_count(), 4);
    doc.set_text(text, "444");
    doc.remove_node(text);
    doc.update(5, Viewport::default(), &mut Proportional);
    assert_eq!(doc.layout_box(sibling).x, 0.);
}

#[test]
fn cached_target_reverses_from_live_sample_not_last_visit() {
    let (mut doc, _, b) = doc_with_section_child(
        "button { width: 80px; height: 40px; opacity: 1; transition: opacity 100ms linear; }
         button:hover { opacity: 0.5; }",
        "button",
    );
    let layouts = doc.layout_run_count();
    for (time, event, opacity) in [
        (10, OVER, 1.),
        (60, UiInputEvent::PointerLeave, 0.75),
        (110, OVER, 0.875),
        (210, UiInputEvent::PointerLeave, 0.5),
    ] {
        doc.dispatch_input(event);
        update(&mut doc, time);
        assert_eq!(doc.computed_style(b).unwrap().opacity, opacity);
    }
    update(&mut doc, 310);
    assert_eq!(doc.computed_style(b).unwrap().opacity, 1.);
    assert!(!update(&mut doc, 311));
    assert_eq!(doc.layout_run_count(), layouts);
}

#[test]
fn nested_z_order_and_recycled_strings_survive_visibility_changes() {
    let mut doc = Document::new();
    doc.add_css(
        "order",
        "section, button { position: absolute; width: 60px; height: 40px; }
        .front { z-index: 3; } .front:hover > button.front { visibility: hidden; }",
    )
    .unwrap();
    let top = doc.create_element(doc.root(), "section");
    doc.set_class(top, "front", true);
    let bottom = doc.create_element(doc.root(), "section");
    let mut ids = Vec::new();
    for (parent, text) in [(top, "A"), (top, "longer B"), (top, "C"), (bottom, "D")] {
        let b = doc.create_element(parent, "button");
        doc.set_text(b, text);
        doc.set_class(b, "front", text == "A");
        ids.push(b);
    }
    for i in 0..5 {
        let hover = i % 2 != 0;
        if i != 0 {
            doc.dispatch_input(if hover {
                OVER
            } else {
                UiInputEvent::PointerLeave
            });
        }
        update(&mut doc, i);
        let labels: Vec<_> = doc
            .display_list()
            .commands
            .iter()
            .filter_map(|c| match c {
                DisplayCommand::TextRun { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let expected = ["D", "longer B", "C", "A"];
        assert_eq!(labels, &expected[..if hover { 3 } else { 4 }]);
        assert_eq!(
            doc.hit_tree().hit_test(12., 12.),
            Some(ids[if hover { 2 } else { 0 }])
        );
    }
}
