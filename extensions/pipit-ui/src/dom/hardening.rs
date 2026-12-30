use crate::dom::{ApproximateTextMeasurer, Document, REAP_NODES, Sheet, Viewport};
use std::collections::HashSet;

fn frame(doc: &mut Document, t: u64) -> crate::dom::FrameState {
    doc.update(t, Viewport::default(), &mut ApproximateTextMeasurer)
}

#[test]
fn invalid_permutations_are_atomic() {
    let mut doc = Document::new();
    let root = doc.root();
    let p = doc.create_element(root, "div");
    let foreign = doc.create_element(root, "div");
    let x = doc.create_element(p, "button");
    let y = doc.create_anchor(p);
    let dead = doc.create_element(p, "div");
    doc.remove_node(dead);
    frame(&mut doc, 0);
    let owned = HashSet::from([x]);
    for bad in [root, p, foreign, dead, y] {
        assert!(doc.reorder_children(p, &[bad, y]).is_err());
        assert!(doc.reorder_subset(p, &owned, &[x, bad], Some(y)).is_err());
    }
    assert!(doc.reorder_children(p, &[x]).is_err());
    assert!(doc.reorder_subset(p, &owned, &[], Some(y)).is_err());
    assert!(doc.reorder_subset(p, &owned, &[x, x], Some(y)).is_err());
    assert!(doc.reorder_subset(p, &owned, &[x], Some(foreign)).is_err());
    assert!(
        doc.reorder_subset(p, &HashSet::from([foreign]), &[x], Some(y))
            .is_err()
    );
    assert_eq!(doc.node(p).unwrap().children.as_slice(), &[x, y]);
    assert!(!frame(&mut doc, 16).needs_redraw);
    doc.reorder_children(p, &[y, x]).unwrap();
    assert_eq!(doc.node(p).unwrap().children.as_slice(), &[y, x]);
}

#[test]
fn sustained_churn_has_bounded_retirement() {
    let mut doc = Document::new();
    let root = doc.root();
    for t in 0..40 {
        doc.clear_children(root);
        for _ in 0..100 {
            doc.create_element(root, "div");
        }
        frame(&mut doc, t);
        assert!(doc.pending_reap_count() <= REAP_NODES);
    }
    assert!(frame(&mut doc, 50).next_wake_ms.is_none());
    assert_eq!(doc.pending_reap_count(), 0);
}

#[test]
fn selector_limits_and_ambiguous_ancestor_chain() {
    for sel in ["div ".repeat(65), ".a".repeat(65536)] {
        let err = pipit_css::parse_stylesheet(&format!("{sel} {{ opacity: 1; }}"), "limits.css")
            .unwrap_err();
        assert!(err.to_string().contains("limits.css"));
    }
    let mut doc = Document::new();
    let mut id = doc.root();
    for _ in 0..80 {
        id = doc.create_element(id, "div");
    }
    let b = doc.create_element(id, "button");
    let tail = format!("{}button", "div ".repeat(32));
    assert!(doc.query_selector(&format!(".missing > {tail}")).is_none());
    assert_eq!(doc.query_selector(&format!(":root > {tail}")), Some(b));
}

#[test]
fn inline_priority_and_same_relative_sheet_name() {
    static A: Sheet = Sheet::from_static("ui/panel.css", "button {opacity:0.2 !important;}", None);
    static B: Sheet = Sheet::from_static("ui/panel.css", "button {width:77px;}", None);
    let mut doc = Document::new();
    let a = doc.attach_static_sheet(&A);
    assert_ne!(a, doc.attach_static_sheet(&B));
    assert_eq!(a, doc.attach_static_sheet(&A));
    let b = doc.create_element(doc.root(), "button");
    for (value, opacity) in [("0.8", 0.2), ("0.8 !important", 0.8), ("0.8", 0.2)] {
        doc.set_inline_style(b, "opacity", value);
        frame(&mut doc, 0);
        assert_eq!(doc.layout_box(b).width, 77.);
        assert_eq!(doc.computed_style(b).unwrap().opacity, opacity);
        doc.set_inline_style(b, "opacity", value);
        assert!(doc.dirty_flags().is_empty());
    }
}

#[test]
fn late_modal_focus_is_styled_in_first_frame() {
    let mut doc = Document::new();
    doc.add_css("focus", "button:focus {opacity:0.4;}").unwrap();
    let modal = doc.create_element(doc.root(), "div");
    doc.set_modal_root(Some(modal));
    let b = doc.create_element(modal, "button");
    frame(&mut doc, 0);
    assert_eq!(doc.focused_node(), Some(b));
    assert_eq!(doc.computed_style(b).unwrap().opacity, 0.4);
    assert!(!frame(&mut doc, 16).needs_redraw);
}

#[test]
fn reversed_delay_and_sampled_inheritance_settle() {
    for direction in ["reverse", "alternate-reverse"] {
        let mut doc = Document::new();
        let css = format!(
            "@keyframes fade {{from {{opacity:0.2;color:#000000;}} to {{opacity:1;color:#ffffff;}}}} section {{ animation:fade 100ms linear 50ms {direction} both; }} span {{color:#ffffff;}}"
        );
        doc.add_css("animation", &css).unwrap();
        let p = doc.create_element(doc.root(), "section");
        let child = doc.create_text(p, "text");
        let fixed = doc.create_element(p, "span");
        for t in [0, 49, 50, 100, 150] {
            frame(&mut doc, t);
            let style = doc.computed_style(p).unwrap();
            if t <= 50 {
                assert_eq!(style.opacity, 1.);
            }
            assert_eq!(style.color, doc.computed_style(child).unwrap().color);
            let white = doc.computed_style(fixed).unwrap().color;
            assert_eq!(white, pipit_css::CssColor::WHITE);
            if t >= 100 {
                assert_ne!(style.color, white);
            }
        }
        assert!(frame(&mut doc, 166).next_wake_ms.is_none());
    }
}

fn clipped_button(css: &str) -> (Document, crate::dom::NodeId, crate::dom::NodeId) {
    let mut doc = Document::new();
    doc.add_css("clip.css", css).unwrap();
    let p = doc.create_element(doc.root(), "section");
    let b = doc.create_element(p, "button");
    frame(&mut doc, 0);
    (doc, p, b)
}

#[test]
fn percentage_radius_and_clipped_transformed_hit_point() {
    let (doc, _, b) = clipped_button(
        "section {width:30px;height:80px;overflow:hidden;transform:translateX(120px);} button {position:absolute;width:80px;height:80px;border-radius:50%;background-color:#fff;}",
    );
    assert_eq!(doc.geometry(b).unwrap().radius, [40.; 4]);
    assert_ne!(doc.hit_tree().hit_test(121., 1.), Some(b));
    assert_eq!(doc.hit_point(b), Some((135., 40.)));
    assert!(
        doc.display_list()
            .commands
            .iter()
            .any(|c| matches!(c,crate::dom::DisplayCommand::Rect{radius,..} if *radius==[40.;4]))
    );
}

#[test]
fn rotated_overflow_exposes_scissor_and_hits_same_corners() {
    let (doc, p, b) = clipped_button(
        "section {position:absolute;left:100px;top:100px;width:100px;height:100px;transform:rotate(45deg);overflow:hidden;} button {position:absolute;left:-100px;top:-100px;width:300px;height:300px;background-color:#fff;}",
    );
    assert_eq!(doc.display_list().scissor_fallbacks, [p]);
    assert_eq!(doc.hit_tree().hit_test(85., 85.), Some(b));
    assert_ne!(doc.hit_tree().hit_test(70., 85.), Some(b));
}
