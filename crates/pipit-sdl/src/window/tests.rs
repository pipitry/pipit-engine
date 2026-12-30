use super::*;

#[test]
fn logical_size_requires_two_positive_sdl_ints() {
    for bad in [i64::MIN, -1, 0, i64::from(i32::MAX) + 1, i64::MAX] {
        for size in [[bad, 1], [1, bad]] {
            assert_eq!(
                logical_size(size, "resize window"),
                Err(crate::Error::Driver {
                    operation: "resize window",
                    detail: "expected positive logical size".into(),
                })
            );
        }
    }
    assert_eq!(
        logical_size([1, i32::MAX], "create window"),
        Ok([1, i32::MAX])
    );
}

fn state() -> WindowState {
    WindowState::new(
        Metrics {
            logical: [320, 200],
            pixels: [640, 400],
            scale: 2.,
        },
        true,
        false,
    )
}

const BUTTON: Mouse = Mouse::Button {
    button: 1,
    down: true,
    clicks: 2,
};
const KEY: Event = Event::Key {
    device: 5,
    scan: 4,
    key: 97,
    modifiers: 1,
    down: true,
    repeat: false,
};
fn touch(device: u64, phase: Phase) -> Event {
    Event::Touch {
        device,
        finger: 1,
        phase,
        position: [0.2, 0.3],
        delta: [0.; 2],
        pressure: 1.,
    }
}
fn mouse(device: u32, action: Mouse) -> Event {
    Event::Mouse {
        device,
        position: [20., 30.],
        action,
    }
}
fn edit() -> Event {
    Event::Editing(Composition {
        text: "拼".into(),
        start: 0,
        length: 1,
    })
}

#[test]
fn filter_full_id_before_wake_or_mutation() {
    for action in [
        Mouse::Motion { delta: [1., 2.] },
        BUTTON,
        Mouse::Wheel { delta: [-1., 0.] },
    ] {
        let mut s = state();
        s.presented();
        assert!(!s.reduce(&mouse(u32::MAX, action)));
        assert_eq!(s.wake(false), Wake::Wait);
        assert_eq!(s.cursor, None);
        assert!(!s.button_down(TOUCH_MOUSE_ID, 1));
        for device in [0, 1, u32::MAX - 1] {
            assert!(s.reduce(&mouse(device, action)));
            assert_eq!(s.cursor, Some([20., 30.]));
            assert_eq!(s.button_down(device, 1), action == BUTTON);
        }
        assert!(s.reduce(&touch(u64::MAX, Phase::Down)));
        assert!(s.touch(u64::MAX, 1).is_some());
    }
}

#[test]
fn blur_or_suspend_clears_all_devices_and_preedit() {
    for event in [
        Event::Focus(false),
        Event::Background(true),
        Event::Minimized(true),
        Event::Hidden(true),
    ] {
        let mut s = state();
        for e in [
            KEY,
            mouse(2, BUTTON),
            touch(3, Phase::Down),
            touch(4, Phase::Down),
            edit(),
        ] {
            s.reduce(&e);
        }
        assert!(s.key_down(5, 4) && s.button_down(2, 1));
        assert!(s.composition.is_some() && s.touch(3, 1).is_some() && s.touch(4, 1).is_some());
        s.reduce(&event);
        s.reduce(&KEY);
        s.reduce(&touch(3, Phase::Move));
        assert!(!s.key_down(5, 4) && !s.button_down(2, 1));
        assert!(s.cursor.is_none() && s.composition.is_none());
        assert_eq!((s.touch(3, 1), s.touch(4, 1)), (None, None));
    }
}

#[test]
fn lifecycle_priority_static_wakeup_and_coordinate_domains() {
    let mut s = state();
    s.presented();
    assert_eq!(s.wake(false), Wake::Wait);
    assert_eq!(s.wake(true), Wake::Draw);
    for e in [
        Event::Resized([400, 250]),
        Event::PixelSize([600, 375]),
        Event::Scale(1.5),
    ] {
        s.reduce(&e);
    }
    assert_eq!(
        s.metrics,
        Metrics {
            logical: [400, 250],
            pixels: [600, 375],
            scale: 1.5
        }
    );
    assert_eq!(s.wake(false), Wake::Draw);
    s.reduce(&Event::Minimized(true));
    s.reduce(&Event::Occluded(true));
    s.reduce(&Event::Minimized(false));
    assert_eq!(s.wake(true), Wake::Throttle);
    s.reduce(&Event::Background(true));
    s.reduce(&Event::Occluded(false));
    assert_eq!(s.wake(true), Wake::Pause);
    s.reduce(&Event::Background(false));
    assert_eq!(s.wake(false), Wake::Draw);
    s.reduce(&edit());
    s.reduce(&Event::Text("拼".into()));
    assert!(s.composition.is_none());
    s.reduce(&touch(0, Phase::Down));
    s.reduce(&touch(0, Phase::Cancel));
    assert_eq!(s.touch(0, 1), None);
    s.reduce(&Event::Close);
    assert_eq!(s.wake(false), Wake::Close);
}

#[cfg(feature = "window")]
#[test]
fn event_layout_and_discriminants_match_installed_headers() {
    assert!(abi::compatible(TOUCH_MOUSE_ID));
    assert!(!abi::compatible(0));
}

#[cfg(feature = "window")]
#[test]
fn cursor_and_title_api_is_available_without_video() {
    let _: fn(&Window) -> &str = Window::title;
    let _: fn(&Window) -> bool = Window::cursor_visible;
    let _: fn(&mut Window, bool) -> Result<(), crate::Error> = Window::set_cursor_visible;
    assert!(Window::new("a\0b", [10, 10], true).is_err());
    assert!(native::restore_cursor(&Event::Focus(false)));
    assert!(!native::restore_cursor(&Event::Focus(true)));
}
