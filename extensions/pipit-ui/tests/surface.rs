//! Window-local native host contract. All positions are physical pixels.
use pipit_ui::{
    CameraTargetId, Error, Rasterizer, SurfaceId, UiRuntime, UiStack, UiSurface,
    dom::{Document, Key, NodeId},
    surface::{
        MouseAction::{self, Down, Move, Up, Wheel},
        SurfaceInput::{self, Focus, PointerLeave},
        TouchPhase::{self, Cancel, End, Start},
        WheelDelta,
    },
    text::{self, Bitmap},
};

#[path = "surface/frames.rs"]
mod frames;
#[path = "surface/gestures.rs"]
mod gestures;

struct Face(u8);

impl Rasterizer for Face {
    fn advance_em(&self, _: char) -> f32 {
        self.0 as f32 / 10.
    }
    fn height_em(&self) -> f32 {
        1.
    }
    fn rasterize(&mut self, _: char) -> Result<Bitmap<'_>, text::Error> {
        Ok(Bitmap {
            width: 1,
            height: 1,
            pixels: std::slice::from_ref(&self.0),
        })
    }
    fn set_scale(&mut self, scale: f32) -> Result<bool, text::Error> {
        if scale == 3. {
            Err(text::Error::InvalidSize)
        } else {
            Ok(false)
        }
    }
}

type Stack = UiStack<Face>;
const A: [f32; 2] = [10., 10.];
const B: [f32; 2] = [65., 10.];

fn surface(doc: Document) -> UiSurface<Face> {
    UiSurface::new(
        CameraTargetId(1),
        UiRuntime::new(doc, Face(5), [32, 32]).unwrap(),
    )
}

fn buttons() -> UiSurface<Face> {
    let mut doc = Document::new();
    doc.add_css(
        "buttons",
        ":root { width:100px; height:40px; flex-direction:row; }
        button { width:50px; height:40px; background-color:#acf; }
        button:active { background-color:#123; }",
    )
    .unwrap();
    for label in ['a', 'b'] {
        let button = doc.create_element(doc.root(), "button");
        doc.set_on_click(button, label);
    }
    surface(doc)
}

fn doc(stack: &Stack, id: SurfaceId) -> &Document {
    stack.get(id).unwrap().document()
}

fn take(stack: &mut Stack, id: SurfaceId) -> Vec<char> {
    stack.get_mut(id).unwrap().document_mut().drain_actions()
}

fn mouse(action: MouseAction, position: [f32; 2]) -> SurfaceInput {
    SurfaceInput::Mouse {
        device: 1,
        action,
        position,
    }
}

fn touch(finger: u64, phase: TouchPhase, position: [f32; 2]) -> SurfaceInput {
    SurfaceInput::Touch {
        device: 10,
        finger,
        phase,
        position,
    }
}

fn key(key: Key) -> SurfaceInput {
    SurfaceInput::KeyDown { key, shift: false }
}

fn draw_order(stack: &mut Stack) -> Vec<SurfaceId> {
    let mut layers = vec![];
    stack
        .prepare_frame()
        .unwrap()
        .draw::<()>(|draw| {
            layers.push(draw.surface);
            Ok(())
        })
        .unwrap();
    layers
}

#[test]
fn input_reverses_paint_order_including_ties_and_gate_changes() {
    let mut stack = Stack::new();
    let high = stack.insert(buttons().with_z_layer(1));
    let low = stack.insert(buttons().with_surface_order(u32::MAX));
    let middle = stack.insert(buttons().with_z_layer(1));
    let top = stack.insert(buttons().with_z_layer(1).with_surface_order(1));
    let click = [mouse(Down, A), mouse(Up, A), key(Key::Enter)];
    stack.advance(0, &click).unwrap(); // First tick, before any draw.
    assert_eq!(draw_order(&mut stack), [low, high, middle, top]);
    assert_eq!(take(&mut stack, top), ['a', 'a']);
    for id in [low, high, middle] {
        assert!(take(&mut stack, id).is_empty());
        assert_eq!(doc(&stack, id).hovered_node(), None);
    }
    stack.get_mut(top).unwrap().set_accepts_input(false);
    stack.advance(1, &click).unwrap();
    assert_eq!(take(&mut stack, middle), ['a', 'a']);
    assert_eq!(draw_order(&mut stack), [low, high, middle, top]);
    stack.get_mut(middle).unwrap().set_enabled(false);
    assert!(stack.advance(2, &click).unwrap().needs_redraw);
    assert_eq!(take(&mut stack, high), ['a', 'a']);
    assert_eq!(draw_order(&mut stack), [low, high, top]);
    stack.get_mut(low).unwrap().set_z_layer(8);
    assert!(stack.advance(3, &[]).unwrap().needs_redraw);
    assert!(doc(&stack, low).hovered_node().is_some());
    assert!(doc(&stack, high).hovered_node().is_none());
    assert_eq!(draw_order(&mut stack), [high, top, low]);
}

#[test]
fn keyboard_eligibility_navigation_and_physical_press_are_independent() {
    let mut stack = Stack::new();
    let low = stack.insert(buttons());
    let top = stack.insert(buttons().with_accepts_keyboard(false));
    stack
        .advance(
            0,
            &[
                mouse(Down, B),
                key(Key::Tab),
                key(Key::Enter),
                key(Key::ArrowRight),
                key(Key::Space),
                key(Key::Escape),
                key(Key::Enter),
                mouse(Up, B),
            ],
        )
        .unwrap();
    assert_eq!(take(&mut stack, low), ['a', 'b']);
    assert_eq!(doc(&stack, low).focused_node(), None);
    assert_eq!(take(&mut stack, top), ['b']);
    stack.get_mut(top).unwrap().set_accepts_keyboard(true);
    stack
        .advance(1, &[mouse(Down, A), key(Key::ArrowRight), key(Key::Enter)])
        .unwrap();
    assert_ne!(
        doc(&stack, top).active_node(),
        doc(&stack, top).focused_node()
    );
    assert_eq!(take(&mut stack, top), ['b']);
    stack.advance(2, &[mouse(Up, A), mouse(Up, B)]).unwrap();
    assert_eq!(take(&mut stack, top), ['a']);
    stack.clear_frame_events();
    assert!(
        stack
            .get_mut(top)
            .unwrap()
            .document_mut()
            .drain_activated()
            .is_empty()
    );
    stack.advance(3, &[key(Key::Space)]).unwrap();
    stack.clear_frame_events();
    assert_eq!(take(&mut stack, top), ['b']);
}

#[test]
fn no_release_transfer_on_stationary_layer_switch_or_reused_surface_index() {
    let mut stack = Stack::new();
    let low = stack.insert(buttons());
    let top = stack.insert(buttons());
    stack.advance(0, &[mouse(Down, A)]).unwrap();
    assert!(doc(&stack, top).active_node().is_some());
    stack.get_mut(top).unwrap().set_enabled(false);
    stack.advance(1, &[mouse(Up, A)]).unwrap();
    assert!(doc(&stack, low).hovered_node().is_some());
    assert!(take(&mut stack, low).is_empty());
    stack.advance(2, &[mouse(Down, A)]).unwrap();
    let removed = stack.remove(low).unwrap();
    assert!(removed.document().active_node().is_none());
    let new = stack.insert(removed);
    assert_ne!(low, new);
    assert!(stack.get(low).is_none());
    stack.advance(3, &[mouse(Up, A)]).unwrap();
    assert!(take(&mut stack, new).is_empty());
    assert!(doc(&stack, new).hovered_node().is_some());
}

#[test]
fn modal_outside_hit_and_ordinary_occlusion_cancel_underlying_owner() {
    let mut stack = Stack::new();
    let low = stack.insert(buttons());
    stack.advance(0, &[mouse(Down, B)]).unwrap();
    let mut overlay = buttons().with_accepts_keyboard(false);
    let d = overlay.document_mut();
    d.set_inline_style(d.root(), "width", "50px");
    let modal = d.root();
    let high = stack.insert(overlay);
    stack
        .advance(1, &[mouse(Up, B), touch(2, Start, B), touch(2, End, B)])
        .unwrap();
    assert_eq!(take(&mut stack, low), ['b', 'b']); // unhit overlay
    stack.advance(2, &[touch(3, Start, B)]).unwrap();
    stack
        .get_mut(high)
        .unwrap()
        .document_mut()
        .set_modal_root(Some(modal));
    stack
        .advance(
            3,
            &[
                touch(3, End, B),
                mouse(Down, B),
                mouse(Up, B),
                key(Key::Enter),
            ],
        )
        .unwrap();
    assert!(take(&mut stack, low).is_empty());
    assert!(!doc(&stack, low).has_active_touch());
    stack.get_mut(high).unwrap().set_enabled(false);
    stack.advance(4, &[mouse(Down, A)]).unwrap();
    stack.get_mut(high).unwrap().set_enabled(true);
    stack.advance(5, &[mouse(Up, A)]).unwrap();
    assert!(take(&mut stack, low).is_empty() && take(&mut stack, high).is_empty());
}

#[test]
fn blur_leave_and_input_gate_cancel_immediately_even_if_restored_in_tick() {
    for (down, up) in [
        (mouse(Down, A), mouse(Up, A)),
        (touch(1, Start, A), touch(1, End, A)),
    ] {
        let mut stack = Stack::new();
        let id = stack.insert(buttons());
        for enabled in [false, true] {
            stack.advance(0, &[down]).unwrap();
            let mut s = stack.get_mut(id).unwrap();
            if enabled {
                s.set_enabled(false);
            } else {
                s.set_accepts_input(false);
            }
            assert_eq!(s.document().active_node(), None);
            assert_eq!(s.document().hovered_node(), None);
            assert!(!s.document().has_active_touch());
            s.set_enabled(true);
            s.set_accepts_input(true);
            stack.advance(1, &[up]).unwrap();
        }
        stack
            .advance(2, &[down, Focus(false), key(Key::Enter), up, down])
            .unwrap();
        assert!(!stack.focused());
        assert_eq!(doc(&stack, id).hovered_node(), None);
        stack
            .advance(3, &[Focus(true), up, down, Focus(false), Focus(true), up])
            .unwrap();
        stack
            .advance(
                4,
                &[mouse(Down, A), PointerLeave, mouse(Move, A), mouse(Up, A)],
            )
            .unwrap();
        assert!(take(&mut stack, id).is_empty());
        stack.advance(5, &[down, up]).unwrap();
        assert_eq!(take(&mut stack, id), ['a']);
    }
}

#[test]
fn touch_handoff_id_reuse_and_synthetic_mouse_never_duplicate_or_steal() {
    let mut stack = Stack::new();
    let id = stack.insert(buttons());
    let synthetic = |action| SurfaceInput::Mouse {
        device: u32::MAX,
        position: A,
        action,
    };
    stack
        .advance(
            0,
            &[
                synthetic(Down),
                touch(1, Start, A),
                synthetic(Up),
                touch(2, Start, B),
                touch(2, End, B),
                PointerLeave,
                touch(1, End, A),
                touch(1, Start, B),
            ],
        )
        .unwrap();
    assert_eq!(take(&mut stack, id), ['a']);
    assert!(doc(&stack, id).has_active_touch());
    stack
        .advance(
            1,
            &[
                SurfaceInput::Touch {
                    device: 99,
                    finger: 1,
                    phase: End,
                    position: B,
                },
                mouse(Up, B),
                touch(1, End, B),
                touch(2, Start, A),
                touch(2, End, B),
                touch(3, Start, B),
                touch(3, Cancel, B),
                touch(3, End, B),
                synthetic(Down),
                synthetic(Up),
                mouse(Down, A),
                SurfaceInput::Mouse {
                    device: 2,
                    position: B,
                    action: Up,
                },
                touch(4, End, B),
                mouse(Up, A),
            ],
        )
        .unwrap();
    assert_eq!(take(&mut stack, id), ['b', 'a']);
}

fn scroll() -> (UiSurface<Face>, NodeId) {
    let mut d = Document::new();
    d.add_css(
        "scroll",
        ":root { width:100px;height:60px;overflow:scroll;flex-direction:column; }
        button { width:100px;height:30px;flex-shrink:0; }",
    )
    .unwrap();
    let root = d.root();
    for ch in 'a'..='h' {
        let button = d.create_element(root, "button");
        d.set_on_click(button, ch);
    }
    (surface(d), root)
}

#[test]
fn wheel_units_boundary_and_same_batch_retargeting() {
    let mut stack = Stack::new();
    let (bottom, other) = scroll();
    let low = stack.insert(bottom);
    let (mut top, root) = scroll();
    top.set_viewport([0; 2], [400, 240], 2., 1.).unwrap();
    let high = stack.insert(top.with_accepts_keyboard(false));
    let wheel = |lines, pixels| {
        mouse(
            Wheel(WheelDelta {
                lines: [0., lines],
                pixels: [0., pixels],
            }),
            A,
        )
    };
    stack
        .advance(0, &[wheel(-1., -10.), mouse(Down, A), mouse(Up, A)])
        .unwrap();
    assert_eq!(doc(&stack, high).scroll_offset(root), [0., 37.]);
    assert_eq!(take(&mut stack, high), ['b']);
    stack
        .advance(1, &[wheel(-10., 0.), wheel(-1., 0.)])
        .unwrap();
    assert_eq!(doc(&stack, high).scroll_offset(root), [0., 180.]);
    assert_eq!(doc(&stack, low).scroll_offset(other), [0.; 2]);
    stack.get_mut(high).unwrap().set_accepts_input(false);
    stack.advance(2, &[wheel(0., -10.)]).unwrap();
    assert_eq!(doc(&stack, low).scroll_offset(other), [0., 10.]);
}

#[test]
fn drag_scroll_outside_top_hit_never_clicks_and_blur_cancels_drag() {
    let mut stack = Stack::new();
    let (bottom, root) = scroll();
    let id = stack.insert(bottom);
    let mut top = buttons();
    top.set_viewport([100, 0], [100, 100], 1., 1.).unwrap();
    stack.insert(top);
    let start = touch(1, Start, [10., 50.]);
    stack.advance(0, &[start, touch(1, End, A)]).unwrap();
    assert_eq!(doc(&stack, id).scroll_offset(root), [0., 40.]);
    stack
        .advance(1, &[start, touch(1, TouchPhase::Move, A)])
        .unwrap();
    assert!(doc(&stack, id).is_touch_scrolling());
    stack
        .advance(2, &[Focus(false), Focus(true), touch(1, End, A)])
        .unwrap();
    assert!(!doc(&stack, id).has_active_touch());
    assert!(take(&mut stack, id).is_empty());
}

#[test]
fn invalid_dpi_and_rasterizer_failure_cancel_before_hit_and_recover() {
    let mut stack = Stack::new();
    let id = stack.insert(buttons());
    let bad_scales =
        [0., -1., f32::NAN, f32::INFINITY, f32::MIN_POSITIVE].map(|scale| ([400, 240], scale));
    // The requested scale is finite but the rounded extent can make the
    // actual physical/logical projection overflow on either axis.
    let overflow = [[1, 1], [1, 5], [5, 1]].map(|pixels| (pixels, f32::MAX));
    for (pixels, scale) in bad_scales.into_iter().chain(overflow) {
        stack.advance(0, &[mouse(Down, A)]).unwrap();
        let mut s = stack.get_mut(id).unwrap();
        assert!(s.set_viewport([0; 2], pixels, scale, 1.).is_err());
        assert_eq!(s.viewport(), None);
        assert_eq!(s.effective_scale(), None);
        assert_eq!(s.document().active_node(), None);
        s.set_viewport([0; 2], [400, 240], 1., 1.).unwrap();
        stack.advance(1, &[mouse(Up, A)]).unwrap();
        assert!(take(&mut stack, id).is_empty());
    }
    stack.advance(2, &[touch(5, Start, A)]).unwrap();
    stack
        .get_mut(id)
        .unwrap()
        .set_viewport([0; 2], [400, 240], 1.5, 2.)
        .unwrap();
    assert_eq!(
        stack.advance(3, &[Focus(false), touch(5, End, A)]),
        Err(Error::Text(text::Error::InvalidSize))
    );
    assert!(!stack.focused());
    assert!(!doc(&stack, id).has_active_touch());
    stack
        .get_mut(id)
        .unwrap()
        .set_viewport([0; 2], [400, 240], 1., 1.)
        .unwrap();
    stack.advance(4, &[Focus(true), touch(5, End, A)]).unwrap();
    assert!(take(&mut stack, id).is_empty());
    assert_eq!(draw_order(&mut stack), [id]);
}

#[test]
fn same_tick_regain_reflows_cancelled_active_style_before_next_hit() {
    let mut stack = Stack::new();
    let mut s = buttons();
    s.document_mut()
        .add_css("move", "button:active { transform: translateX(120px); }")
        .unwrap();
    let id = stack.insert(s);
    stack
        .advance(
            0,
            &[mouse(Down, A), Focus(false), Focus(true), mouse(Down, A)],
        )
        .unwrap();
    assert!(doc(&stack, id).active_node().is_some());
    stack.get_mut(id).unwrap().set_camera(CameraTargetId(9));
    assert!(doc(&stack, id).active_node().is_none());
    stack.advance(1, &[mouse(Up, A)]).unwrap();
    assert!(take(&mut stack, id).is_empty());
}

#[test]
fn old_mouse_release_cannot_finish_a_new_layers_primary_touch() {
    let mut stack = Stack::new();
    let lower = stack.insert(buttons());
    stack.advance(0, &[mouse(Down, A)]).unwrap();
    assert!(doc(&stack, lower).active_node().is_some());
    let upper = stack.insert(buttons().with_z_layer(3));
    stack
        .advance(
            1,
            &[
                touch(7, Start, B),
                touch(9, Start, A),
                mouse(Up, A),
                touch(9, End, A),
            ],
        )
        .unwrap();
    assert!(doc(&stack, upper).has_active_touch());
    assert!(doc(&stack, lower).active_node().is_none());
    assert!(take(&mut stack, lower).is_empty());
    assert!(take(&mut stack, upper).is_empty());
    stack.advance(2, &[touch(7, End, B), mouse(Up, B)]).unwrap();
    assert_eq!(take(&mut stack, upper), ['b']);
    assert!(take(&mut stack, lower).is_empty());
}

#[test]
fn unchanged_label_repositions_before_late_font_replaces_coverage() {
    let mut d = Document::new();
    d.add_css(
        "label",
        "span {width:200px;height:50px;font-size:20px;text-align:left;}",
    )
    .unwrap();
    let label = d.create_element(d.root(), "span");
    d.set_text(label, "AA");
    let mut stack = Stack::new();
    let id = stack.insert(surface(d));
    for (tick, left, advance, coverage) in [
        (0, 0., 10., Some(5)),
        (1, 180., 10., None),
        (2, 172., 14., Some(7)),
    ] {
        if tick == 1 {
            stack.get_mut(id).unwrap().document_mut().set_inline_style(
                label,
                "text-align",
                "right",
            );
        } else if tick == 2 {
            stack
                .get_mut(id)
                .unwrap()
                .replace_fonts(pipit_ui::FontBook::new(Face(7)));
        }
        assert!(stack.advance(tick, &[]).unwrap().needs_redraw);
        let mut seen = false;
        stack
            .prepare_frame()
            .unwrap()
            .draw::<()>(|draw| {
                seen = true;
                let f = draw.frame;
                assert_eq!(f.instances.len(), 2);
                assert_eq!(f.instances[0].rect[0], left);
                assert_eq!(f.instances[1].rect[0], left + advance);
                assert_eq!(
                    f.uploads().first().map(|u| u.rows().next().unwrap()[0]),
                    coverage
                );
                Ok(())
            })
            .unwrap();
        assert!(seen);
        assert_eq!(doc(&stack, id).text(label), "AA");
        assert!(!stack.advance(tick, &[]).unwrap().needs_redraw);
    }
}
