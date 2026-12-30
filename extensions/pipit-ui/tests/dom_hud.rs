//! Run with `forge test --locked --release -p pipit-ui --test dom_hud -- --nocapture`.
use pipit_ui::dom::{
    ApproximateTextMeasurer, CustomSlotId, DisplayCommand, Document, NodeId, UiInputEvent,
    Viewport, css::CssColor,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
};

struct Probe;

#[global_allocator]
static ALLOCATOR: Probe = Probe;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

fn count() {
    CALLS.with(|n| n.set(n.get().wrapping_add(1)));
}

// SAFETY: count only on the calling thread, without allocating; forward each
// pointer and layout unchanged to the same backing allocator.
unsafe impl GlobalAlloc for Probe {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn allocations(f: impl FnOnce()) -> usize {
    let before = CALLS.get();
    f();
    CALLS.get().wrapping_sub(before)
}

struct Hud {
    doc: Document,
    button: NodeId,
    label: NodeId,
    score: NodeId,
    time: u64,
}

impl Hud {
    fn new(geometry: bool) -> Self {
        let mut doc = Document::new();
        doc.add_css(
            "hud.css",
            r#"
            :root { width: 100%; height: 100%; font-family: Sans; --ink: #fff; }
            section { width: 480px; height: 360px; overflow: hidden;
                      background-image: linear-gradient(180deg, #222, #444); }
            button { width: 100px; height: 48px; background-color: #000; padding: 4px; }
            button:hover { background-color: var(--ink); color: #000; opacity: 0.8;
                           box-shadow: 0px 2px 3px #222; }
            span { width: 64px; height: 28px; }
            ul { flex-direction: column; width: 96px; height: 300px; }
            li { height: 22px; background-color: #333; }
            canvas { width: 32px; height: 32px; }
        "#,
        )
        .unwrap();
        if geometry {
            doc.add_css("sizes.css", "button:hover { width: 132px; padding: 8px; }")
                .unwrap();
        }
        let panel = doc.create_element(doc.root(), "section");
        let button = doc.create_element(panel, "button");
        let label = doc.create_text(button, "Play");
        let score = doc.create_element(panel, "span");
        doc.set_text(score, "100");
        let list = doc.create_element(panel, "ul");
        for _ in 0..12 {
            let item = doc.create_element(list, "li");
            doc.set_text(item, "Item");
        }
        let icon = doc.create_element(panel, "canvas");
        doc.set_custom_slot(icon, Some(CustomSlotId("preview".into())));
        doc.set_image_src(icon, Some("icon.png"));
        doc.update(0, Viewport::default(), &mut ApproximateTextMeasurer);
        Self {
            doc,
            button,
            label,
            score,
            time: 0,
        }
    }

    fn step(&mut self, i: u64, case: Case) {
        let on = i.is_multiple_of(2);
        let over = on && case.pointer();
        if case.pointer() {
            let event = if on {
                UiInputEvent::PointerMove { x: 20., y: 20. }
            } else {
                UiInputEvent::PointerLeave
            };
            assert!(self.doc.dispatch_input(event));
        }
        let digits = if on && matches!(case, Case::Text | Case::Both) {
            "101"
        } else {
            "100"
        };
        if matches!(case, Case::Text | Case::Both) {
            self.doc.set_text(self.score, digits);
        }
        self.time += 16;
        let frame = self
            .doc
            .update(self.time, Viewport::default(), &mut ApproximateTextMeasurer);
        assert_eq!(frame.needs_redraw, !matches!(case, Case::Idle));
        let expanded = over && matches!(case, Case::Geometry);
        let width = if expanded { 132. } else { 100. };
        assert_eq!(self.doc.layout_box(self.button).width, width);
        assert_eq!(
            self.doc.layout_box(self.label).x,
            if expanded { 8. } else { 4. }
        );
        assert_eq!(self.doc.layout_box(self.score).x, width);
        assert_eq!(
            self.doc.hit_tree().hit_test(110., 12.),
            Some(if expanded { self.button } else { self.score })
        );
        let color = if over {
            CssColor::WHITE
        } else {
            CssColor::BLACK
        };
        assert_eq!(
            self.doc
                .computed_style(self.button)
                .unwrap()
                .background_color,
            color
        );
        let commands = &self.doc.display_list().commands;
        assert!(commands.iter().any(|c| matches!(c,
            DisplayCommand::Rect { color: c, rect, .. } if *c == color && rect.width == width
        )));
        assert!(commands.iter().any(|c| matches!(c,
            DisplayCommand::TextRun { node, text, .. } if *node == self.score && text == digits
        )));
        assert!(commands.iter().any(|c| matches!(c,
            DisplayCommand::TextRun { node, color: c, .. } if *node == self.label && *c != color
        )));
        assert!(self.doc.canvas_slot("preview").unwrap().visible);
    }
}

#[derive(Debug, Clone, Copy)]
enum Case {
    Hover,
    Text,
    Both,
    Idle,
    Geometry,
}

impl Case {
    fn pointer(self) -> bool {
        matches!(self, Self::Hover | Self::Both | Self::Geometry)
    }

    fn measure(self) {
        let mut hud = Hud::new(matches!(self, Self::Geometry));
        for i in 0..4 {
            hud.step(i, self);
        }
        let n = if matches!(self, Self::Idle) { 300 } else { 100 };
        let layouts = hud.doc.layout_run_count();
        let paints = hud.doc.display_list().version;
        let styles = hud.doc.restyle_run_count();
        let calls = allocations(|| {
            for i in 0..n {
                hud.step(i, self);
            }
        });
        let layouts = hud.doc.layout_run_count() - layouts;
        let paints = hud.doc.display_list().version - paints;
        let styles = hud.doc.restyle_run_count() - styles;
        println!("{self:?} n={n}: alloc={calls} layout={layouts} paint={paints} style={styles}");
        assert_eq!(paints, if matches!(self, Self::Idle) { 0 } else { n });
        assert_eq!(styles, if self.pointer() { n } else { 0 });
        if matches!(self, Self::Geometry) {
            assert_eq!(layouts, n);
        } else {
            assert_eq!(layouts, 0);
            assert_eq!(calls, 0, "{self:?} allocated after warm-up");
        }
    }
}

#[test]
fn live_hud() {
    let control = allocations(|| drop(black_box(Box::new(123_u64))));
    println!("positive control: alloc={control}");
    assert_eq!(control, 1);
    for case in [
        Case::Hover,
        Case::Text,
        Case::Both,
        Case::Idle,
        Case::Geometry,
    ] {
        case.measure();
    }
}
