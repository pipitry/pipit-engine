//! Real hidden-window resize on the main thread; input is injected, not HID.
#[path = "../src/window/abi.rs"]
mod abi;
#[path = "support/resize.rs"]
mod resize;
use abi::*;
use pipit_sdl::window::{Composition, Event, Mouse, Phase, TOUCH_MOUSE_ID, Window, WindowState};
use std::ffi::{CStr, c_char};

unsafe extern "C" {
    fn SDL_PushEvent(event: *mut Raw) -> bool;
    fn SDL_GetVersion() -> i32;
    fn SDL_GetCurrentVideoDriver() -> *const c_char;
    fn SDL_GetWindowFromID(id: u32) -> *mut std::ffi::c_void;
    fn SDL_GetWindowFlags(window: *mut std::ffi::c_void) -> u64;
}

fn inject(window: u32) {
    let header = |kind| Header {
        kind,
        ..Default::default()
    };
    let mut raw = Raw { bytes: [0; 128] };
    let push = |e: &mut Raw| {
        // SAFETY: each matching arm is initialized; any strings are static.
        assert!(unsafe { SDL_PushEvent(e) });
    };
    let window_event = |kind| WindowEvent {
        header: header(kind),
        window,
        size: [0, 0],
    };
    raw.window = window_event(FOCUS_GAINED);
    push(&mut raw);
    let position = [3., 4.];
    for which in [TOUCH_MOUSE_ID, 7] {
        raw.motion = Motion {
            header: header(MOTION),
            window,
            which,
            position,
            delta: [1., 2.],
            state: 0,
        };
        push(&mut raw);
        raw.button = Button {
            header: header(BUTTON_DOWN),
            window,
            which,
            button: 1,
            down: 1,
            clicks: 2,
            position,
            padding: 0,
        };
        push(&mut raw);
        raw.wheel = Wheel {
            header: header(WHEEL),
            window,
            which,
            delta: [1., -2.],
            direction: FLIPPED,
            position,
            ticks: [1, -2],
        };
        push(&mut raw);
    }
    raw.touch = Finger {
        header: header(DOWN),
        device: 5,
        finger: 1 << 40,
        position: [0.25, 0.75],
        pressure: 0.5,
        window,
        delta: [0., 0.],
    };
    push(&mut raw);
    raw.key = Key {
        header: header(KEY_DOWN),
        window,
        which: 9,
        scan: 4,
        key: 97,
        down: 1,
        ..Default::default()
    };
    push(&mut raw);
    raw.edit = Edit {
        input: Text {
            header: header(EDITING),
            window,
            text: c"组合".as_ptr(),
        },
        start: 1,
        length: 1,
    };
    push(&mut raw);
    raw.text = Text {
        header: header(TEXT),
        window,
        text: c"完成".as_ptr(),
    };
    push(&mut raw);
    raw.window = window_event(FOCUS_LOST);
    push(&mut raw);
    raw.window = window_event(CLOSE);
    push(&mut raw);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert!(compatible(TOUCH_MOUSE_ID) && !compatible(0));
    let mut window = Window::new("Pipit input probe", [320, 200], true)?;
    assert!(Window::new("competing pump", [1, 1], true).is_err());
    let metrics = window.metrics()?;
    assert_eq!(metrics.logical, [320, 200]);
    assert!(metrics.pixels.iter().all(|&n| n > 0));
    // SAFETY: video and the queried ID remain live until the window is dropped.
    unsafe {
        let handle = SDL_GetWindowFromID(window.id());
        assert!(!handle.is_null());
        assert_ne!(
            SDL_GetWindowFlags(handle) & 0x8,
            0,
            "expected SDL_WINDOW_HIDDEN"
        );
        let name = SDL_GetCurrentVideoDriver();
        assert!(!name.is_null());
        let driver = CStr::from_ptr(name);
        println!(
            "SDL={} video={driver:?} hidden {metrics:?}",
            SDL_GetVersion()
        );
    }
    let id = window.id();
    assert_eq!(window.surface().window_id(), id);
    assert!(window.set_logical_size([0, 200]).is_err());
    assert_eq!(window.metrics()?, metrics);
    let size = [416, 256];
    window.set_logical_size(size)?;
    println!("before poll: {:?}", window.metrics()?);
    let metrics = resize::observe(metrics, size, || Ok((window.poll()?, window.metrics()?)))?;
    assert_eq!(window.id(), id);
    window.set_ime(true)?;
    while window.poll()?.is_some() {}
    inject(id);
    // Exercise the foreground reducer without actually mapping the native window.
    let mut s = WindowState::new(metrics, false, false);
    let mut events = Vec::new();
    while let Some(event) = window.poll()? {
        if event == Event::Focus(false) {
            assert!(s.key_down(9, 4) && s.button_down(7, 1));
            assert_eq!(s.touch(5, 1 << 40), Some([0.25, 0.75]));
        }
        assert!(s.reduce(&event));
        if event == Event::Focus(false) {
            assert!(!s.focused() && !s.key_down(9, 4) && !s.button_down(7, 1));
            assert!(s.touch(5, 1 << 40).is_none());
        }
        events.push(event);
        if events.last() == Some(&Event::Close) {
            break;
        }
    }
    let mouse = |action| Event::Mouse {
        device: 7,
        position: [3., 4.],
        action,
    };
    assert_eq!(
        events,
        [
            Event::Focus(true),
            mouse(Mouse::Motion { delta: [1., 2.] }),
            mouse(Mouse::Button {
                button: 1,
                down: true,
                clicks: 2
            }),
            mouse(Mouse::Wheel { delta: [-1., 2.] }),
            Event::Touch {
                device: 5,
                finger: 1 << 40,
                phase: Phase::Down,
                position: [0.25, 0.75],
                delta: [0.; 2],
                pressure: 0.5
            },
            Event::Key {
                device: 9,
                scan: 4,
                key: 97,
                modifiers: 0,
                down: true,
                repeat: false
            },
            Event::Editing(Composition {
                text: "组合".into(),
                start: 1,
                length: 1
            }),
            Event::Text("完成".into()),
            Event::Focus(false),
            Event::Close,
        ]
    );
    window.set_ime(false)?;
    println!("13 pushed; 10 retained; blur released key, button and touch");
    Ok(())
}
