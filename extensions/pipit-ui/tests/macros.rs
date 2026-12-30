//! Deliberately import only the public facade, never the compiler's dependencies.
use pipit_ui::dom::{ApproximateTextMeasurer, Document, NodeId, RetainedComponent, Viewport};
use pipit_ui::{UiTemplate, css, dom as custom_dom, sheet, ui};

type Action = ();

#[derive(UiTemplate)]
#[ui(html = "tests/fixtures/badge.html", css = "tests/fixtures/badge.css", action = Action)]
struct Badge {
    label: String,
}

#[derive(UiTemplate)]
#[ui(html = "tests/fixtures/badge.html", css = "tests/fixtures/badge.css", action = Action, dom = "custom_dom")]
struct CustomBadge {
    label: String,
}

#[test]
fn caller_relative_templates_and_inline_macros_share_one_document() {
    let mut doc = Document::new();
    let root = doc.root();
    let a = Badge::mount(
        &mut doc,
        root,
        &Badge {
            label: "default".into(),
        },
    );
    let b = CustomBadge::mount(
        &mut doc,
        root,
        &CustomBadge {
            label: "override".into(),
        },
    );
    let external = sheet!("tests/fixtures/badge.css");
    assert_eq!(external.source_name(), Badge::SHEET.source_name());
    assert_eq!(external.source_name(), CustomBadge::SHEET.source_name());
    doc.attach_static_sheet(css!("button { background-color: #112233; }"));
    doc.attach_static_sheet(css! { button { opacity: 0.5; } });
    let mut button = NodeId::default();
    ui!(retain doc, root => { button(ref = &mut button) { "before" } });
    ui!(patch doc => { button { text = "after" } });
    doc.update(0, Viewport::default(), &mut ApproximateTextMeasurer);
    assert_eq!(doc.text(Badge::slot(&a)), "default");
    assert_eq!(doc.text(CustomBadge::slot(&b)), "override");
    assert_eq!(doc.computed_style(Badge::slot(&a)).unwrap().opacity, 0.75);
    assert_eq!(doc.text(button), "after");
    let style = doc.computed_style(button).unwrap();
    assert_eq!(style.background_color.to_css_string(), "#112233");
    assert_eq!(style.opacity, 0.5);
}
