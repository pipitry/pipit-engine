//! Isolated to the test binary. Count Rust allocations on this test thread,
//! including default GlobalAlloc realloc and alloc_zeroed implementations.
use super::{Event, Rasterizer, Stamp, scene};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
};

#[global_allocator]
static COUNTER: Counter = Counter;
struct Counter;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: System is the sole allocator; no pointer/layout is changed or retained.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = CALLS.try_with(|v| v.set(v.get().saturating_add(1)));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn count(f: impl FnOnce()) -> usize {
    let before = CALLS.get();
    f();
    CALLS.get() - before
}

fn probe(font: impl Rasterizer) {
    let scene::Hud {
        mut ui,
        score,
        button,
        ..
    } = scene::mount(font);
    let vp = scene::narrow();
    let events = [Event::PointerMove { x: 260., y: 32. }, Event::PointerLeave];
    let digits = ["902", "135", "471", "680"];
    for (i, label) in digits.iter().enumerate() {
        ui.set_fixed_text(score, Some(label));
        ui.advance(i as u64, vp, &events[i % 2..=i % 2]);
        assert!(ui.prepare_frame().unwrap().dirty);
    }
    let control = count(|| {
        black_box(vec![0u8; black_box(128)]);
    });
    assert!(control > 0);
    let idle = count(|| super::idle_frames(&mut ui, 4));
    let layout = ui.document().layout_run_count();
    let changes = count(|| {
        for i in 0..1000 {
            assert!(ui.set_fixed_text(score, Some(black_box(digits[i % 4]))));
            ui.advance(304 + i as u64, vp, &[]);
            let frame = ui.prepare_frame().unwrap();
            assert!(frame.dirty && frame.uploads().is_empty());
            black_box(frame.bytes());
        }
    });
    assert_eq!(layout, ui.document().layout_run_count());
    ui.set_fixed_text(score, None);
    // Exercise genuine CSS :hover and DOM text changes. Keep the upstream
    // cascade/layout cost visible; it is not part of the emission budget.
    let mut dom = 0;
    let mut emission = 0;
    let mut last_color = None;
    let mut variants = Vec::new();
    for i in 0..100 {
        let hover = i % 2 == 0;
        dom += count(|| {
            ui.document_mut().set_text(score, digits[i % 4]);
            ui.advance(1304 + i as u64, vp, std::slice::from_ref(&events[i % 2]));
        });
        assert_eq!(ui.document().hovered_node() == Some(button), hover);
        if i < 2 {
            variants.push(ui.document().display_list().clone());
        }
        emission += count(|| {
            let frame = ui.prepare_frame().unwrap();
            check_toggle(&frame, &mut last_color);
        });
    }
    // An already-resolved HUD can switch :hover variants AND patch the
    // counter inside the measured region, with no upstream restyle at all.
    let (_, mut emitter) = ui.into_parts();
    emitter.set_fixed_text(score, Some(digits[3]));
    let switches = count(|| {
        for i in 0..1000 {
            let list = &variants[black_box(i % 2)];
            assert!(emitter.set_fixed_text(score, Some(digits[i % 4])));
            let frame = emitter.emit(list, vp.into()).unwrap();
            check_toggle(&frame, &mut last_color);
        }
    });
    eprintln!(
        "Rust allocations: idle x300={idle}, fixed digits x1000={changes}, cached hover + digits x1000={switches}, live hover + DOM digits x100: emission={emission}, upstream update={dom}, positive control={control}"
    );
    assert_eq!((idle, changes, switches, emission), (0, 0, 0, 0));
}

fn check_toggle(frame: &super::Frame<'_>, last_color: &mut Option<[f32; 4]>) {
    assert!(frame.dirty && frame.uploads().is_empty());
    let panel = frame
        .instances
        .iter()
        .find(|q| q.kind == super::Kind::Panel as u32)
        .unwrap();
    assert_ne!(*last_color, Some(panel.color));
    *last_color = Some(panel.color);
    black_box(frame.bytes());
}

#[test]
fn bitmap() {
    probe(Stamp::default());
}

#[cfg(feature = "ttf")]
#[test]
fn native() {
    let host = pipit_ui::text::TtfHost::new().unwrap();
    probe(scene::native(&host));
}

#[test]
fn multi_surface() {
    use pipit_ui::{
        CameraTargetId, UiStack, UiSurface,
        surface::{MouseAction, SurfaceInput},
    };
    let mut stack = UiStack::with_capacity(8, 8);
    let buttons = std::array::from_fn::<_, 8, _>(|i| {
        let scene::Hud { ui, button, .. } = scene::mount(Stamp::default());
        let mut s = UiSurface::new(CameraTargetId(i as u64), ui).with_surface_order((7 - i) as u32);
        s.set_viewport([0; 2], [640, 480], 2., 1.).unwrap();
        (stack.insert(s), button)
    });
    let motion = SurfaceInput::Mouse {
        device: 1,
        position: [520., 64.],
        action: MouseAction::Move,
    };
    let check_hover = |stack: &UiStack<Stamp>, hovered: bool| {
        for (i, (surface, button)) in buttons.into_iter().enumerate() {
            let d = stack.get(surface).unwrap().document();
            let hit = hovered && i == 0;
            assert_eq!(d.hovered_node(), hit.then_some(button));
            let color = d.computed_style(button).unwrap().background_color;
            assert_eq!(
                color.to_css_string(),
                if hit { "#469ac4" } else { "#214975" }
            );
        }
    };
    let present = |stack: &mut UiStack<Stamp>, ms, input: &[SurfaceInput], steady| {
        let state = stack.advance(ms, input).unwrap();
        let prepared = stack.prepare_frame().unwrap();
        assert_eq!(prepared.slots().all().len(), 8);
        assert_eq!(
            prepared.slots().get("world").unwrap().camera,
            CameraTargetId(0)
        );
        let mut draws = 0;
        prepared
            .draw::<()>(|draw| {
                draws += 1;
                assert_eq!(draw.camera.0, 8 - draws);
                if steady {
                    assert!(
                        !state.needs_redraw && !draw.frame.dirty && draw.frame.uploads().is_empty()
                    );
                }
                black_box(draw.frame.bytes());
                let slot = draw.frame.physical_slots().next().unwrap();
                assert!(draw.geometry(slot).unwrap().is_effectively_visible());
                Ok(())
            })
            .unwrap();
        assert_eq!(draws, 8);
        stack.clear_frame_events();
    };
    present(&mut stack, 0, &[motion], false);
    check_hover(&stack, true);
    present(&mut stack, 1, &[SurfaceInput::PointerLeave], false);
    check_hover(&stack, false);
    let positive = count(|| drop(black_box(Box::new(123_u64))));
    let idle = count(|| {
        for i in 2..302 {
            present(&mut stack, i, &[], true);
        }
    });
    check_hover(&stack, false);
    present(&mut stack, 302, &[motion], false);
    check_hover(&stack, true);
    let stationary = count(|| {
        for i in 303..603 {
            present(&mut stack, i, &[], true);
        }
    });
    check_hover(&stack, true);
    let repeated = count(|| {
        for i in 603..903 {
            present(&mut stack, i, &[motion], true);
        }
    });
    check_hover(&stack, true);
    eprintln!(
        "8 surfaces x300: idle={idle}, stationary={stationary}, repeated={repeated}, positive control={positive}"
    );
    assert!(positive > 0);
    assert_eq!((idle, stationary, repeated), (0, 0, 0));
}
