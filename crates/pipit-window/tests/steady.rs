use pipit_window::{
    Event, Metrics, Mouse,
    input::{InputSnapshot, KeyCode},
};
use std::hint::black_box;

mod allocations {
    pipit_sdl::allocation_probe!();
}

#[test]
fn steady_snapshot() {
    let metrics = Metrics {
        logical: [640, 480],
        pixels: [1280, 960],
        scale: 2.,
    };
    let mut snapshot = InputSnapshot::new(metrics, true);
    let mouse = |action| Event::Mouse {
        device: 1,
        position: [50., 10.],
        action,
    };
    let batch: [Event; 16] = std::array::from_fn(|i| match i {
        15 => Event::Focus(true),
        14 => Event::Focus(false),
        13 => mouse(Mouse::Wheel { delta: [0., 1.] }),
        12 => mouse(Mouse::Motion { delta: [1., 0.] }),
        11 => mouse(Mouse::Button {
            button: 1,
            down: true,
            clicks: 1,
        }),
        _ => Event::Key {
            device: 3,
            scan: 4 + i as u32,
            key: 0,
            modifiers: 0,
            down: true,
            repeat: false,
        },
    });
    let mut frame = || {
        snapshot.begin_frame();
        for e in black_box(&batch) {
            assert!(snapshot.reduce(e));
        }
        assert!(snapshot.just_released(KeyCode::KeyA));
        assert!(black_box(&snapshot).focus_lost_this_frame());
    };
    frame();
    allocations::check("1000 frames x 16 events", || {
        for _ in 0..1000 {
            frame();
        }
    });
}
