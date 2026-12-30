use super::*;

#[path = "gestures_aba.rs"]
mod aba;

fn scroll_layer(stack: &mut Stack, origin: [u32; 2], size: [u32; 2]) -> (SurfaceId, NodeId) {
    let (mut s, root) = scroll();
    s.set_viewport(origin, size, 1., 1.).unwrap();
    (stack.insert(s), root)
}

#[test]
fn primary_finger_outlives_misses_disabled_and_removed_surfaces() {
    for case in ["miss", "disabled", "removed"] {
        let mut stack = Stack::new();
        let mut s = buttons();
        s.set_viewport([0; 2], [100, 40], 1., 1.).unwrap();
        let id = stack.insert(s);
        let top = (case != "miss").then(|| stack.insert(buttons()));
        let p = if case == "miss" { [101., 10.] } else { A };
        stack.advance(0, &[touch(1, Start, p)]).unwrap();
        if let Some(top) = top {
            if case == "removed" {
                stack.remove(top).unwrap();
            } else {
                stack.get_mut(top).unwrap().set_enabled(false);
            }
        }
        let tap = [touch(2, Start, B), touch(2, End, B)];
        stack.advance(1, &tap).unwrap();
        assert_eq!(take(&mut stack, id), [], "{case}");
        stack.advance(2, &[touch(1, End, p)]).unwrap();
        stack.advance(3, &tap).unwrap();
        assert_eq!(take(&mut stack, id), ['b']);
    }
}

#[test]
fn only_matching_cancel_or_blur_frees_a_missed_primary() {
    let mut stack = Stack::new();
    let id = stack.insert(buttons());
    let miss = touch(1, Start, [-1., 10.]);
    let wrong_device = SurfaceInput::Touch {
        device: 99,
        finger: 1,
        phase: Cancel,
        position: A,
    };
    let tap = [touch(2, Start, B), touch(2, End, B)];
    stack
        .advance(0, &[miss, wrong_device, touch(1, Start, A)])
        .unwrap();
    assert!(!doc(&stack, id).has_active_touch());
    stack.advance(1, &tap).unwrap();
    assert!(take(&mut stack, id).is_empty());
    stack.advance(2, &[touch(1, Cancel, A)]).unwrap();
    stack.advance(3, &tap).unwrap();
    stack
        .advance(4, &[miss, Focus(false), Focus(true)])
        .unwrap();
    stack.advance(5, &tap).unwrap();
    assert_eq!(take(&mut stack, id), ['b', 'b']);
}

#[test]
fn sibling_modal_stops_background_drag_but_keeps_actions_and_modal_focus() {
    let mut d = Document::new();
    d.add_css(
        "modal",
        ":root { width:200px;height:60px; }
        section { width:100px;height:60px;overflow:scroll;flex-direction:column; }
        #modal { position:absolute;left:100px;top:0px;width:100px;height:60px; }
        button { width:100px;height:30px;flex-shrink:0; }",
    )
    .unwrap();
    let list = d.create_element(d.root(), "section");
    for ch in 'a'..='h' {
        let button = d.create_element(list, "button");
        d.set_on_click(button, ch);
    }
    let modal = d.create_element(d.root(), "div");
    d.set_id(modal, Some("modal"));
    let accept = d.create_element(modal, "button");
    d.set_on_click(accept, 'm');
    let mut stack = Stack::new();
    let id = stack.insert(surface(d));
    stack
        .advance(
            0,
            &[
                mouse(Down, A),
                mouse(Up, A),
                touch(1, Start, [10., 50.]),
                touch(1, TouchPhase::Move, [10., 30.]),
            ],
        )
        .unwrap();
    assert!(doc(&stack, id).is_touch_scrolling());
    let offset = doc(&stack, id).scroll_offset(list);
    assert_eq!(offset, [0., 20.]);
    let mut layer = stack.get_mut(id).unwrap();
    let d = layer.document_mut();
    d.set_modal_root(Some(modal));
    let still_dragging = d.has_active_touch();
    stack.advance(1, &[touch(1, TouchPhase::Move, A)]).unwrap();
    assert_eq!(
        (doc(&stack, id).scroll_offset(list), still_dragging),
        (offset, false)
    );
    assert_eq!(doc(&stack, id).focused_node(), Some(accept));
    // The invalid host capture cannot keep blocking a real mouse either.
    let m = [110., 10.];
    stack
        .advance(2, &[mouse(Down, m), mouse(Up, m), touch(1, End, A)])
        .unwrap();
    assert_eq!(take(&mut stack, id), ['a', 'm']);
}

#[test]
fn modal_round_trip_between_ticks_invalidates_only_the_old_press() {
    let mut stack = Stack::new();
    let id = stack.insert(buttons());
    stack.advance(0, &[mouse(Down, A)]).unwrap();
    let mut layer = stack.get_mut(id).unwrap();
    let d = layer.document_mut();
    d.set_modal_root(Some(d.root()));
    d.set_modal_root(None);
    stack.advance(1, &[mouse(Up, A)]).unwrap();
    assert!(take(&mut stack, id).is_empty());
    stack.advance(2, &[mouse(Down, B)]).unwrap();
    stack
        .get_mut(id)
        .unwrap()
        .document_mut()
        .set_modal_root(None);
    stack.advance(3, &[mouse(Up, B)]).unwrap();
    assert_eq!(take(&mut stack, id), ['b']);
}

#[test]
fn only_changed_coordinate_transforms_cancel_gestures() {
    for (origin, dpi, zoom, changed) in [
        ([0, 0], 1., 1., false),
        ([0, 0], 2., 0.5, false),
        ([0, 0], 2., 1., true),
        ([0, 0], 1., 2., true),
        ([0, 25], 1., 1., true),
    ] {
        let mut stack = Stack::new();
        let (id, root) = scroll_layer(&mut stack, [0; 2], [200, 120]);
        stack.advance(0, &[touch(1, Start, [10., 50.])]).unwrap();
        stack
            .get_mut(id)
            .unwrap()
            .set_viewport(origin, [200, 120], dpi, zoom)
            .unwrap();
        stack.advance(1, &[touch(1, End, [10., 49.])]).unwrap();
        assert_eq!(doc(&stack, id).scroll_offset(root), [0.; 2]);
        assert_eq!(
            take(&mut stack, id),
            if changed { vec![] } else { vec!['b'] }
        );
    }
}

#[test]
fn outside_end_includes_final_drag_without_clicking() {
    for explicit_move in [true, false] {
        let mut stack = Stack::new();
        let (id, root) = scroll_layer(&mut stack, [0, 100], [100, 60]);
        let end = [10., 90.];
        stack.advance(0, &[touch(1, Start, [10., 150.])]).unwrap();
        if explicit_move {
            stack
                .advance(1, &[touch(1, TouchPhase::Move, end)])
                .unwrap();
        }
        stack.advance(2, &[touch(1, End, end)]).unwrap();
        assert_eq!(doc(&stack, id).scroll_offset(root), [0., 60.]);
        assert!(!doc(&stack, id).has_active_touch());
        assert!(take(&mut stack, id).is_empty());
    }
    // The same wide button covers both DOM points, but only the first is in view.
    let mut stack = Stack::new();
    let mut s = buttons();
    s.set_viewport([0; 2], [20, 40], 1., 1.).unwrap();
    let id = stack.insert(s);
    stack
        .advance(0, &[touch(1, Start, [19., 10.]), touch(1, End, [20., 10.])])
        .unwrap();
    assert!(take(&mut stack, id).is_empty());
}

#[test]
fn wheel_retargets_hover_after_scroll_without_stealing_touch() {
    let mut stack = Stack::new();
    let left = stack.insert(buttons());
    let (right, root) = scroll_layer(&mut stack, [100, 0], [100, 60]);
    let wheel = mouse(
        Wheel(WheelDelta {
            lines: [0., -1.],
            ..Default::default()
        }),
        [110., 10.],
    );
    stack.advance(0, &[mouse(Move, A)]).unwrap();
    assert!(doc(&stack, left).hovered_node().is_some());
    stack.advance(1, &[wheel]).unwrap();
    let d = doc(&stack, right);
    assert_eq!(d.scroll_offset(root), [0., 32.]);
    assert_eq!(doc(&stack, left).hovered_node(), None);
    assert_eq!(
        d.hovered_node(),
        Some(d.hit_tree().hit_test(10., 10.).unwrap())
    );
    stack
        .advance(2, &[touch(1, Start, A), wheel, touch(1, End, A)])
        .unwrap();
    assert_eq!(take(&mut stack, left), ['a']);
    assert_eq!(doc(&stack, right).scroll_offset(root), [0., 32.]);
    assert_eq!(doc(&stack, right).hovered_node(), None);
}

#[test]
fn inserted_surface_cannot_carry_a_capture_or_presentation_between_windows() {
    for (press, release) in [
        (touch(1, Start, A), touch(1, End, A)),
        (mouse(Down, A), mouse(Up, A)),
    ] {
        let mut a = Stack::new();
        let mut b = Stack::new();
        let old = a.insert(buttons());
        a.advance(0, &[press]).unwrap();
        assert_eq!(draw_order(&mut a), [old]);
        let s = a.remove(old).unwrap();
        assert_erased(&mut a, 1, &[]);
        let new = b.insert(s);
        assert_eq!(doc(&b, new).active_node(), None);
        assert!(!doc(&b, new).has_active_touch());
        let repaint = b.get(new).unwrap().needs_redraw();
        b.advance(1, &[release]).unwrap();
        assert_eq!((take(&mut b, new), repaint), (vec![], true));
        b.advance(2, &[press, release]).unwrap();
        assert_eq!(take(&mut b, new), ['a']);
    }
    // Even an idle surface with no pseudo-state changes must be presented anew.
    let mut a = Stack::new();
    let mut b = Stack::new();
    let old = a.insert(buttons());
    assert_eq!(draw_order(&mut a), [old]);
    assert!(!a.get(old).unwrap().needs_redraw());
    let moved = a.remove(old).unwrap();
    let new = b.insert(moved);
    assert!(b.get(new).unwrap().needs_redraw());
}

fn present_windows_with_touch(pressed: &mut Stack, idle: &mut Stack) {
    pressed.advance(0, &[touch(1, Start, A)]).unwrap();
    draw_order(pressed);
    draw_order(idle);
    assert!(!pressed.advance(0, &[]).unwrap().needs_redraw);
    assert!(!idle.advance(0, &[]).unwrap().needs_redraw);
}

fn swap_documents(a: &mut Stack, left: SurfaceId, b: &mut Stack, right: SurfaceId) {
    std::mem::swap(
        a.get_mut(left).unwrap().document_mut(),
        b.get_mut(right).unwrap().document_mut(),
    );
}

fn second_mouse(action: MouseAction) -> SurfaceInput {
    SurfaceInput::Mouse {
        device: 2,
        action,
        position: B,
    }
}

fn assert_released(stack: &Stack, id: SurfaceId) {
    let d = doc(stack, id);
    assert_eq!(d.active_node(), None);
    assert!(!d.has_active_touch());
    assert_eq!(d.focused_node(), None);
}

fn assert_clears_once(stack: &mut Stack, id: SurfaceId) {
    stack.get_mut(id).unwrap().set_enabled(false);
    assert_erased(stack, 3, &[]);
}

fn assert_erased(stack: &mut Stack, tick: u64, events: &[SurfaceInput]) {
    assert!(stack.advance(tick, events).unwrap().needs_redraw);
    assert!(draw_order(stack).is_empty());
    assert!(!stack.advance(tick + 1, &[]).unwrap().needs_redraw);
}

#[test]
fn remove_insert_round_trip_retires_both_captures_and_presentations() {
    let (mut a, mut b) = (Stack::new(), Stack::new());
    let old = a.insert(buttons());
    a.advance(0, &[mouse(Down, A)]).unwrap();
    assert_eq!(draw_order(&mut a), [old]);
    let away = b.insert(a.remove(old).unwrap());
    assert_released(&b, away);
    assert!(b.advance(1, &[second_mouse(Down)]).unwrap().needs_redraw);
    assert!(doc(&b, away).active_node().is_some());
    assert_eq!(draw_order(&mut b), [away]);
    let back = a.insert(b.remove(away).unwrap());
    assert!(a.get(old).is_none() && b.get(away).is_none());
    assert!(a.advance(2, &[mouse(Up, B)]).unwrap().needs_redraw);
    assert_released(&a, back);
    assert_eq!(take(&mut a, back), []);
    assert_erased(&mut b, 2, &[second_mouse(Up)]);
    assert_eq!(draw_order(&mut a), [back]);
    assert_clears_once(&mut a, back);
}

#[test]
fn round_trip_cannot_pair_a_local_capture_with_a_foreign_press() {
    let (mut a, mut b) = (Stack::new(), Stack::new());
    let left = a.insert(buttons());
    let right = b.insert(buttons());
    a.advance(0, &[mouse(Down, A)]).unwrap();
    assert!(doc(&a, left).active_node().is_some());
    draw_order(&mut a);
    draw_order(&mut b);
    swap_documents(&mut a, left, &mut b, right);
    assert!(b.advance(1, &[second_mouse(Down)]).unwrap().needs_redraw);
    let d = doc(&b, right);
    assert_eq!(
        d.active_node(),
        Some(d.hit_tree().hit_test(B[0], B[1]).unwrap())
    );
    draw_order(&mut b);
    swap_documents(&mut a, left, &mut b, right);
    let repaint = a.advance(2, &[mouse(Up, B)]).unwrap().needs_redraw;
    assert_eq!(take(&mut a, left), []);
    assert!(repaint && b.advance(2, &[second_mouse(Up)]).unwrap().needs_redraw);
    assert_eq!(take(&mut b, right), []);
    for (stack, id) in [(&mut a, left), (&mut b, right)] {
        assert_released(stack, id);
        assert_eq!(draw_order(stack), [id]);
        assert_clears_once(stack, id);
    }
}

#[test]
fn round_trip_after_foreign_draw_invalidates_both_presentations() {
    let (mut a, mut b) = (Stack::new(), Stack::new());
    let left = a.insert(buttons());
    let mut white = buttons();
    white
        .document_mut()
        .add_css("change", "button {background-color:#fff;}")
        .unwrap();
    let right = b.insert(white);
    draw_order(&mut a);
    draw_order(&mut b);
    assert_eq!(
        doc(&a, left).display_list().version,
        doc(&b, right).display_list().version
    );
    swap_documents(&mut a, left, &mut b, right);
    // A prepared frame alone must rebind, even with equal display versions.
    assert!(b.get(right).unwrap().needs_redraw());
    b.prepare_frame()
        .unwrap()
        .draw::<()>(|draw| {
            assert!(draw.frame.dirty);
            assert_ne!(draw.frame.instances[0].color, [1.; 4]);
            Ok(())
        })
        .unwrap();
    swap_documents(&mut a, left, &mut b, right);
    assert!(a.get(left).unwrap().needs_redraw());
    assert!(a.advance(2, &[]).unwrap().needs_redraw);
    assert!(b.advance(2, &[]).unwrap().needs_redraw);
    assert_clears_once(&mut a, left);
    assert_clears_once(&mut b, right);
}

#[test]
fn swapped_documents_leave_the_primary_finger_in_its_original_window() {
    let (mut a, mut b) = (Stack::new(), Stack::new());
    let left = a.insert(buttons());
    let right = b.insert(buttons());
    assert_eq!(left, right); // Stack-local keys alone cannot detect the swap.
    present_windows_with_touch(&mut a, &mut b);
    swap_documents(&mut a, left, &mut b, right);

    let tap = [touch(2, Start, B), touch(2, End, B)];
    let release = touch(1, End, A);
    let repaint = b.advance(1, &[release]).unwrap().needs_redraw;
    assert_released(&b, right);
    assert_eq!(doc(&b, right).hovered_node(), None);
    b.advance(2, &tap).unwrap();
    b.advance(3, &[mouse(Down, A), mouse(Up, A)]).unwrap();
    assert_eq!(take(&mut b, right), ['b', 'a']);
    assert!(repaint && b.get(right).unwrap().needs_redraw());
    assert!(!doc(&b, right).has_active_touch());
    assert!(a.advance(1, &tap).unwrap().needs_redraw);
    a.advance(2, &[release]).unwrap();
    assert!(take(&mut a, left).is_empty());
    a.advance(3, &tap).unwrap();
    assert_eq!(take(&mut a, left), ['b']);
    assert_clears_once(&mut a, left);
    assert_clears_once(&mut b, right);
}

#[test]
fn assigned_document_rebinds_before_prepare_and_leaves_old_pixels_dirty() {
    let (mut a, mut b) = (Stack::new(), Stack::new());
    let dest = a.insert(buttons());
    let src = b.insert(buttons());
    present_windows_with_touch(&mut b, &mut a);
    let replacement = std::mem::take(b.get_mut(src).unwrap().document_mut());
    b.get_mut(src).unwrap().set_enabled(false);
    *a.get_mut(dest).unwrap().document_mut() = replacement;
    let _ = a.prepare_frame().unwrap();
    assert_released(&a, dest);
    assert_eq!(doc(&a, dest).hovered_node(), None);
    assert!(a.get(dest).unwrap().needs_redraw());
    a.advance(1, &[touch(1, End, A), mouse(Down, B), mouse(Up, B)])
        .unwrap();
    assert_eq!(take(&mut a, dest), ['b']);
    assert_erased(&mut b, 1, &[]);
}

#[test]
fn fresh_document_releases_old_capture_before_other_device_input() {
    let mut stack = Stack::new();
    let other = stack.insert(buttons());
    let owner = stack.insert(buttons());
    stack.advance(0, &[mouse(Down, A)]).unwrap();
    draw_order(&mut stack);
    *stack.get_mut(owner).unwrap().document_mut() = Document::new();
    let click = [second_mouse(Down), second_mouse(Up), mouse(Up, B)];
    assert!(stack.advance(1, &click).unwrap().needs_redraw);
    assert_eq!(take(&mut stack, other), ['b']);
    assert_eq!(take(&mut stack, owner), []);
    assert_released(&stack, owner);
    assert_eq!(draw_order(&mut stack), [other, owner]);
    assert!(!stack.advance(2, &[]).unwrap().needs_redraw);
}

fn swap_idle_layers_during_touch() -> (Stack, Stack, SurfaceId, SurfaceId, SurfaceId) {
    let (mut a, mut b) = (Stack::new(), Stack::new());
    let owner = a.insert(buttons());
    let (left, _) = scroll_layer(&mut a, [100, 0], [100, 60]);
    let (right, _) = scroll_layer(&mut b, [100, 0], [100, 60]);
    present_windows_with_touch(&mut a, &mut b);
    swap_documents(&mut a, left, &mut b, right);
    (a, b, owner, left, right)
}

#[test]
fn idle_replacement_redraws_without_disturbing_another_surfaces_capture() {
    let (mut a, mut b, owner, _, right) = swap_idle_layers_during_touch();
    assert!(a.advance(1, &[]).unwrap().needs_redraw);
    assert!(b.advance(1, &[]).unwrap().needs_redraw);
    assert!(b.get(right).unwrap().needs_redraw());
    draw_order(&mut b);
    assert!(!b.advance(2, &[]).unwrap().needs_redraw);
    a.advance(2, &[touch(1, End, A)]).unwrap();
    assert_eq!(take(&mut a, owner), ['a']);
}

#[test]
fn unrelated_slot_survives_round_trip_replacement_and_removal() {
    let (mut a, mut b, owner, left, right) = swap_idle_layers_during_touch();
    assert!(b.advance(1, &[]).unwrap().needs_redraw);
    draw_order(&mut b);
    swap_documents(&mut a, left, &mut b, right);
    assert!(a.advance(2, &[]).unwrap().needs_redraw);
    draw_order(&mut a);
    *a.get_mut(left).unwrap().document_mut() = Document::new();
    draw_order(&mut a);
    let away = b.insert(a.remove(left).unwrap());
    draw_order(&mut b);
    a.insert(b.remove(away).unwrap());
    a.advance(3, &[touch(1, End, A)]).unwrap();
    assert_eq!(take(&mut a, owner), ['a']);
}

#[test]
fn narrowing_modal_preserves_keyboard_focus_until_it_leaves_scope() {
    let mut d = Document::new();
    let outer = d.root();
    let inner = d.create_element(outer, "section");
    let sibling = d.create_element(outer, "section");
    let [a, b, c] = [inner, inner, sibling].map(|p| d.create_element(p, "button"));
    for (id, action) in [(a, 'a'), (b, 'b'), (c, 'c')] {
        d.set_on_click(id, action);
    }
    d.set_modal_root(Some(outer));
    let mut stack = Stack::new();
    let id = stack.insert(surface(d));
    stack.advance(0, &[key(Key::Tab)]).unwrap();
    let mut layer = stack.get_mut(id).unwrap();
    let d = layer.document_mut();
    assert_eq!(d.focused_node(), Some(b));
    d.set_modal_root(Some(inner));
    stack.advance(1, &[key(Key::Enter)]).unwrap();
    let mut layer = stack.get_mut(id).unwrap();
    let d = layer.document_mut();
    assert_eq!(d.focused_node(), Some(b));
    assert!(
        d.node(b)
            .unwrap()
            .pseudo
            .contains(pipit_ui::dom::PseudoState::FOCUS_VISIBLE)
    );
    d.set_modal_root(Some(sibling));
    assert_eq!(d.focused_node(), Some(c));
    stack.advance(2, &[key(Key::Enter)]).unwrap();
    assert_eq!(take(&mut stack, id), ['b', 'c']);
    let mut layer = stack.get_mut(id).unwrap();
    let d = layer.document_mut();
    d.set_focusable(c, false);
    d.set_modal_root(Some(outer));
    assert_eq!(d.focused_node(), Some(a));
    d.set_disabled(a, true);
    d.set_modal_root(Some(inner));
    assert_eq!(d.focused_node(), Some(b));
}

#[test]
fn independent_wheel_does_not_move_or_claim_another_mouses_press() {
    let wheel = |device| SurfaceInput::Mouse {
        device,
        position: [110., 10.],
        action: Wheel(WheelDelta {
            lines: [0., -1.],
            ..Default::default()
        }),
    };
    for same_tick in [true, false] {
        let mut stack = Stack::new();
        let left = stack.insert(buttons());
        let (right, root) = scroll_layer(&mut stack, [100, 0], [100, 60]);
        let down = mouse(Down, A);
        let up = mouse(Up, A);
        if same_tick {
            stack.advance(0, &[down, wheel(2), up]).unwrap();
        } else {
            stack.advance(0, &[down]).unwrap();
            let pressed = doc(&stack, left).active_node().unwrap();
            stack.advance(1, &[wheel(2)]).unwrap();
            assert_eq!(doc(&stack, left).hovered_node(), Some(pressed));
            assert_eq!(doc(&stack, left).active_node(), Some(pressed));
            stack.advance(2, &[up]).unwrap();
        }
        assert_eq!(take(&mut stack, left), ['a']);
        assert_eq!(doc(&stack, right).scroll_offset(root), [0., 32.]);
        stack
            .advance(3, &[touch(1, Start, A), wheel(2), touch(1, End, A)])
            .unwrap();
        assert_eq!(take(&mut stack, left), ['a']);
        stack
            .advance(
                4,
                &[
                    touch(2, Start, [-1., 0.]),
                    wheel(2),
                    touch(2, Cancel, A),
                    wheel(u32::MAX),
                ],
            )
            .unwrap();
        assert_eq!(doc(&stack, right).scroll_offset(root), [0., 32.]);
    }
}
