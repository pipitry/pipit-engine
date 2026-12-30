//! Window policy and event reduction without a platform runtime.
//! Enable `sdl` to poll native events on the main thread.
#![cfg_attr(
    feature = "sdl",
    doc = r#"
```no_run
use pipit_window::{Window, WindowState, Error};
let mut window = Window::new("Pipit", [320, 200], false)?;
let mut state = WindowState::new(window.metrics()?, true, false);
while let Some(event) = window.poll()? {
    state.reduce(&event);
}
# Ok::<(), Error>(())
```
The event pump must stay on the main thread.
```compile_fail,E0277
fn require_send<T: Send>() {}
require_send::<pipit_window::Window>();
```
"#
)]

pub use pipit_sdl::window::{
    Composition, Event, Metrics, Mouse, Phase, SafeAreaInsets, TOUCH_MOUSE_ID, Wake, WindowState,
};
#[cfg(feature = "sdl")]
pub use pipit_sdl::{
    Error,
    window::{Surface, Window, WindowOptions},
};
use std::time::Duration;

pub mod clock;
pub mod input;

/// Per-window update policy shared by native runners and headless hosts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateMode {
    Continuous,
    ReactiveLowPower(Duration),
}
impl UpdateMode {
    pub const fn continuous() -> Self {
        Self::Continuous
    }
    pub const fn reactive_low_power(delay: Duration) -> Self {
        Self::ReactiveLowPower(delay)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowHostSettings {
    pub focused_mode: UpdateMode,
    pub unfocused_mode: UpdateMode,
}
impl WindowHostSettings {
    pub const fn mode(&self, focused: bool) -> UpdateMode {
        if focused {
            self.focused_mode
        } else {
            self.unfocused_mode
        }
    }

    pub const fn continuous() -> Self {
        Self {
            focused_mode: UpdateMode::Continuous,
            unfocused_mode: UpdateMode::Continuous,
        }
    }
    pub fn game() -> Self {
        Self {
            focused_mode: UpdateMode::Continuous,
            unfocused_mode: UpdateMode::ReactiveLowPower(Duration::from_millis(16)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_input_wakes_and_focus_loss_releases_buttons() {
        let metrics = Metrics {
            logical: [320, 200],
            pixels: [640, 400],
            scale: 2.,
        };
        let mut state = WindowState::new(metrics, true, false);
        let settings = WindowHostSettings::game();
        let press = |device| Event::Mouse {
            device,
            position: [12., 34.],
            action: Mouse::Button {
                button: 1,
                down: true,
                clicks: 1,
            },
        };
        state.presented();
        assert!(!state.reduce(&press(TOUCH_MOUSE_ID)));
        assert_eq!(state.wake(false), Wake::Wait);
        assert!(state.reduce(&press(1)));
        assert!(state.button_down(1, 1));
        assert_eq!(state.wake(false), Wake::Draw);
        assert_eq!(settings.mode(state.focused()), UpdateMode::Continuous);
        state.reduce(&Event::Focus(false));
        assert!(!state.button_down(1, 1));
        assert_eq!(
            settings.mode(state.focused()),
            UpdateMode::reactive_low_power(Duration::from_millis(16))
        );
    }
}
