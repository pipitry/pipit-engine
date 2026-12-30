use super::*;
use crate::{Composition, TOUCH_MOUSE_ID};

fn snapshot() -> InputSnapshot {
    InputSnapshot::new(
        Metrics {
            logical: [160, 90],
            pixels: [320, 270],
            scale: 2.,
        },
        true,
    )
}

#[test]
fn memory_pressure_does_not_suspend_input() {
    let mut input = snapshot();
    assert!(input.reduce(&key(1, true)));
    assert!(input.reduce(&Event::LowMemory));
    assert!(input.has_focus() && !input.focus_lost_this_frame());
    assert!(input.reduce(&key(1, false)));
    assert!(input.reduce(&Event::Background(true)));
    assert!(input.reduce(&Event::LowMemory));
}

#[test]
fn stable_identifiers_are_bijective() {
    for &key in KeyCode::ALL {
        assert_eq!(KeyCode::from_stable_name(key.as_stable_name()), Some(key));
        if let Some(scan) = key.to_sdl_scancode() {
            assert_eq!(KeyCode::from_sdl_scancode(scan), Some(key));
        }
    }
    assert_eq!(KeyCode::from_sdl_scancode(4), Some(KeyCode::KeyA));
    assert_eq!(KeyCode::from_sdl_scancode(231), Some(KeyCode::SuperRight));
    for (scan, key) in [
        (204, KeyCode::NumpadHash),
        (208, KeyCode::NumpadMemoryStore),
        (271, KeyCode::MediaPlayPause),
        (282, KeyCode::BrowserBack),
    ] {
        assert_eq!(key.to_sdl_scancode(), Some(scan));
        assert_eq!(KeyCode::from_sdl_scancode(scan), Some(key));
    }
    for key in [KeyCode::NumpadStar, KeyCode::FnLock, KeyCode::F35] {
        assert_eq!(key.to_sdl_scancode(), None);
    }
    assert_eq!(KeyCode::from_sdl_scancode(u32::MAX), None);
    for raw in 0..=255 {
        let button = MouseButton::from_sdl_button(raw);
        assert_eq!(button.to_sdl_button(), Some(raw));
        assert_eq!(
            MouseButton::from_stable_name(button.as_stable_name()),
            Some(button)
        );
    }
    for n in 0..=u16::MAX {
        let other = MouseButton::Other(n);
        assert_eq!(
            MouseButton::from_stable_name(other.as_stable_name()),
            Some(other)
        );
    }
    for bad in [
        "",
        "Keya",
        "4",
        "Space ",
        "MouseLeft",
        "Other(01)",
        "Other(+1)",
        "Other(65536)",
    ] {
        assert_eq!(KeyCode::from_stable_name(bad), None);
        assert_eq!(MouseButton::from_stable_name(bad), None);
    }
}

fn key(device: u32, down: bool) -> Event {
    Event::Key {
        device,
        scan: 44,
        key: 0,
        modifiers: 0,
        down,
        repeat: false,
    }
}
fn contact(finger: u64, phase: Phase) -> Event {
    Event::Touch {
        device: 7,
        finger,
        phase,
        position: [0.4, 0.1],
        delta: [0.; 2],
        pressure: 0.5,
    }
}
fn editing() -> Event {
    Event::Editing(Composition {
        text: "入力".into(),
        start: 1,
        length: 1,
    })
}

#[test]
fn loss_and_gain_survive_one_batch_and_do_not_resurrect_hover() {
    let mut input = snapshot();
    let click = Event::Mouse {
        device: 0,
        position: [1., 2.],
        action: Mouse::Button {
            button: 3,
            down: true,
            clicks: 1,
        },
    };
    for event in [
        key(1, true),
        click.clone(),
        editing(),
        contact(8, Phase::Down),
    ] {
        assert!(input.reduce(&event));
    }
    assert!(input.just_pressed(MouseButton::Right));
    assert_eq!(input.cursor_physical(), Some([2., 6.]));
    input.begin_frame();
    assert!(input.pressed(KeyCode::Space) && !input.just_pressed(KeyCode::Space));
    assert_eq!(input.preedit().unwrap().text, "入力");
    input.reduce(&Event::Focus(false));
    assert!(!input.reduce(&click));
    input.reduce(&Event::Focus(true));
    assert!(input.focus_lost_this_frame() && input.focus_gained_this_frame() && input.has_focus());
    assert!(input.just_released(KeyCode::Space) && input.just_released(MouseButton::Right));
    assert!(!input.pressed(KeyCode::Space) && !input.pressed(MouseButton::Right));
    assert!(
        input.cursor_logical().is_none() && input.touches().is_empty() && input.preedit().is_none()
    );
    input.reduce(&key(1, true));
    assert!(input.just_pressed(KeyCode::Space) && input.just_released(KeyCode::Space));
    input.begin_frame();
    input.reduce(&Event::Focus(true));
    assert!(!input.focus_lost_this_frame() && !input.focus_gained_this_frame());
    assert!(!input.just_released(MouseButton::Right));
}

#[test]
fn multiple_devices_scroll_and_text_have_separate_lifetimes() {
    let mut s = snapshot();
    for e in [key(2, true), key(3, true), key(2, false)] {
        s.reduce(&e);
    }
    assert!(s.pressed(KeyCode::Space) && !s.just_released(KeyCode::Space));
    s.reduce(&key(3, false));
    assert!(s.just_released(KeyCode::Space));
    for device in [TOUCH_MOUSE_ID, 1, 2] {
        let wheel = Event::Mouse {
            device,
            position: [5., 7.],
            action: Mouse::Wheel { delta: [2., -1.] },
        };
        assert_eq!(s.reduce(&wheel), device != TOUCH_MOUSE_ID);
    }
    assert_eq!(s.wheel_delta(), [4., -2.]);
    s.reduce(&Event::PixelSize([160, 180]));
    assert_eq!(s.cursor_physical(), Some([5., 14.]));
    s.reduce(&editing());
    s.reduce(&Event::Text("中".into()));
    s.reduce(&Event::Text("a".into()));
    assert!(!s.reduce(&Event::Text("界".repeat(400))));
    assert!(s.overflowed() && s.preedit().is_none());
    assert_eq!(s.committed_text(), "中a");
    s.begin_frame();
    assert!(!s.overflowed() && s.committed_text().is_empty());
    assert_eq!(s.wheel_delta(), [0.; 2]);
}

#[test]
fn bounded_contacts_and_lifecycle_gating() {
    let mut s = snapshot();
    for finger in 0..32 {
        assert!(s.reduce(&contact(finger, Phase::Down)));
    }
    assert!(!s.reduce(&contact(32, Phase::Down)) && s.overflowed());
    assert!(s.reduce(&contact(3, Phase::Cancel)));
    assert!(s.reduce(&contact(32, Phase::Down)));
    assert_eq!(s.touches().len(), 32);
    s.reduce(&Event::Background(true));
    assert!(s.touches().is_empty());
    assert!(!s.reduce(&key(0, true)));
    s.reduce(&Event::Background(false));
    s.reduce(&contact(3, Phase::Move));
    assert!(s.touches().is_empty());
}

#[test]
fn legacy_physical_key_names_remain_bindable() {
    // Frozen physical_keys list from the window host, not derived from KeyCode::ALL.
    const LEGACY: &str = "Backquote Backslash BracketLeft BracketRight Comma Digit0 Digit1 Digit2 Digit3 Digit4 Digit5
    Digit6 Digit7 Digit8 Digit9 Equal IntlBackslash IntlRo IntlYen KeyA KeyB KeyC KeyD KeyE
    KeyF KeyG KeyH KeyI KeyJ KeyK KeyL KeyM KeyN KeyO KeyP KeyQ KeyR KeyS KeyT KeyU KeyV
    KeyW KeyX KeyY KeyZ Minus Period Quote Semicolon Slash AltLeft AltRight Backspace
    CapsLock ContextMenu ControlLeft ControlRight Enter SuperLeft SuperRight ShiftLeft
    ShiftRight Space Tab Convert KanaMode Lang1 Lang2 Lang3 Lang4 Lang5 NonConvert Delete
    End Help Home Insert PageDown PageUp ArrowDown ArrowLeft ArrowRight ArrowUp NumLock
    Numpad0 Numpad1 Numpad2 Numpad3 Numpad4 Numpad5 Numpad6 Numpad7 Numpad8 Numpad9
    NumpadAdd NumpadBackspace NumpadClear NumpadClearEntry NumpadComma NumpadDecimal
    NumpadDivide NumpadEnter NumpadEqual NumpadHash NumpadMemoryAdd NumpadMemoryClear
    NumpadMemoryRecall NumpadMemoryStore NumpadMemorySubtract NumpadMultiply NumpadParenLeft
    NumpadParenRight NumpadStar NumpadSubtract Escape Fn FnLock PrintScreen ScrollLock Pause
    BrowserBack BrowserFavorites BrowserForward BrowserHome BrowserRefresh BrowserSearch
    BrowserStop Eject LaunchApp1 LaunchApp2 LaunchMail MediaPlayPause MediaSelect MediaStop
    MediaTrackNext MediaTrackPrevious Power Sleep AudioVolumeDown AudioVolumeMute
    AudioVolumeUp WakeUp Meta Hyper Turbo Abort Resume Suspend Again Copy Cut Find Open
    Paste Props Select Undo Hiragana Katakana F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 F13 F14
    F15 F16 F17 F18 F19 F20 F21 F22 F23 F24 F25 F26 F27 F28 F29 F30 F31 F32 F33 F34 F35";
    let missing: Vec<_> = LEGACY
        .split_whitespace()
        .filter(|name| {
            KeyCode::from_stable_name(name).is_none_or(|key| key.as_stable_name() != *name)
        })
        .collect();
    assert!(
        missing.is_empty(),
        "{} missing keys: {missing:?}",
        missing.len()
    );
}

fn rejected_unchanged(input: &mut InputSnapshot, event: Event) {
    let mut expected = input.clone();
    expected.overflow = true;
    assert!(!input.reduce(&event));
    assert!(
        expected == *input,
        "partial update: preedit={:?} cursor={:?}",
        input.preedit(),
        input.cursor_logical()
    );
}

#[test]
fn editing_overflow_preserves_snapshot() {
    let mut input = snapshot();
    assert!(input.reduce(&editing()));
    rejected_unchanged(
        &mut input,
        Event::Editing(Composition {
            text: "中".repeat(342),
            start: 2,
            length: 0,
        }),
    );
    for (start, length) in [(1, 1), (-2, 0), (0, -2), (i32::MAX, i32::MAX)] {
        input.begin_frame();
        rejected_unchanged(
            &mut input,
            Event::Editing(Composition {
                text: "中".into(),
                start,
                length,
            }),
        );
    }
    assert!(input.reduce(&Event::Editing(Composition {
        text: "a".repeat(1024),
        start: -1,
        length: -1,
    })));
}

#[test]
fn commit_overflow_preserves_snapshot() {
    let mut input = snapshot();
    assert!(input.reduce(&Event::Text("a".repeat(1022))));
    assert!(input.reduce(&editing()));
    rejected_unchanged(&mut input, Event::Text("中".into()));
}

#[test]
fn button_overflow_preserves_snapshot() {
    let mut input = snapshot();
    let click = |device| Event::Mouse {
        device,
        position: [device as f32, 8.],
        action: Mouse::Button {
            button: 1,
            down: true,
            clicks: 1,
        },
    };
    for device in 0..512 {
        assert!(input.reduce(&click(device)));
    }
    rejected_unchanged(&mut input, click(512));
    assert!(input.reduce(&click(0)));
}
