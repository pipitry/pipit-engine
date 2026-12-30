use super::*;
use pipit_ui::SurfaceMut;

fn toggle_input(s: &mut SurfaceMut<'_, Face>) {
    s.set_accepts_input(false);
    s.set_accepts_input(true);
}

fn gated_round_trip(
    [press, release]: [SurfaceInput; 2],
    other: Option<[SurfaceInput; 2]>,
    gate: impl FnOnce(&mut SurfaceMut<'_, Face>),
) {
    let (mut a, mut b) = (Stack::new(), Stack::new());
    let (left, right) = (a.insert(buttons()), b.insert(buttons()));
    a.advance(0, &[press]).unwrap();
    if let Some([down, _]) = other {
        b.advance(0, &[down]).unwrap();
    }
    draw_order(&mut a);
    draw_order(&mut b);
    let button = doc(&a, left).hit_tree().hit_test(A[0], A[1]).unwrap();
    assert_eq!(doc(&a, left).active_node(), Some(button));
    swap_documents(&mut a, left, &mut b, right);
    gate(&mut a.get_mut(left).unwrap());
    swap_documents(&mut a, left, &mut b, right);

    let rebind_pending = a.get(left).unwrap().needs_redraw();
    a.advance(1, &[release]).unwrap();
    let d = doc(&a, left);
    assert_eq!((d.active_node(), d.has_active_touch()), (None, false));
    assert!(rebind_pending);
    assert_eq!(d.focused_node(), Some(button));
    assert_eq!(take(&mut a, left), []);
    if let Some([_, up]) = other {
        assert!(doc(&b, right).active_node().is_some());
        b.advance(1, &[up]).unwrap();
        assert_eq!(take(&mut b, right), ['b']);
    }
    let next = [
        touch(2, Start, B),
        touch(2, End, B),
        mouse(Down, A),
        mouse(Up, A),
    ];
    a.advance(2, &next).unwrap();
    assert_eq!(take(&mut a, left), ['b', 'a']);
}

#[test]
fn mouse_gate_only_cancels_the_home_press() {
    let click = [mouse(Down, A), mouse(Up, A)];
    gated_round_trip(click, None, toggle_input);
    gated_round_trip(
        click,
        Some([second_mouse(Down), second_mouse(Up)]),
        toggle_input,
    );
}

#[test]
fn touch_gate_only_cancels_the_home_press() {
    let tap = [touch(1, Start, A), touch(1, End, A)];
    let other = Some([touch(3, Start, B), touch(3, End, B)]);
    gated_round_trip(tap, other, toggle_input);
    gated_round_trip(tap, other, |s| {
        s.set_enabled(false);
        s.set_enabled(true);
    });
    gated_round_trip(tap, other, |s| {
        let size = s.viewport().unwrap().physical;
        assert!(s.set_viewport([0; 2], size, 0., 1.).is_err());
        s.set_viewport([0; 2], size, 1., 1.).unwrap();
    });
    gated_round_trip(tap, other, |s| {
        let view = s.viewport().unwrap();
        let bad =
            s.set_viewport_with_metrics([0; 2], view.physical, 1., 1., 0., view.logical.safe_area);
        assert!(bad.is_err());
        s.set_viewport([0; 2], view.physical, 1., 1.).unwrap();
    });
}

#[test]
fn matched_gate_rechecks_press_at_sync_but_keeps_focus_and_actions() {
    let mut stack = Stack::new();
    let id = stack.insert(buttons());
    stack.advance(0, &[mouse(Down, A), mouse(Up, A)]).unwrap();
    let mut s = stack.get_mut(id).unwrap();
    s.set_camera(CameraTargetId(2));
    let d = s.document_mut();
    d.dispatch_input(pipit_ui::dom::UiInputEvent::TouchStart { x: B[0], y: B[1] });
    let focus = d.active_node().unwrap();
    let _ = stack.prepare_frame().unwrap();
    let d = doc(&stack, id);
    assert!(!d.has_active_touch());
    assert_eq!(d.active_node(), None);
    assert_eq!(d.focused_node(), Some(focus));
    assert_eq!(take(&mut stack, id), ['a']);
}
