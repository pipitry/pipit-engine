//! Single-window event reduction. Mouse coordinates are logical, touches normalized.
#[cfg(feature = "window")]
mod abi;
#[cfg(all(
    feature = "window",
    any(target_os = "macos", target_os = "windows", target_os = "linux")
))]
mod clipboard;
#[cfg(feature = "window")]
mod handles;
#[cfg(feature = "window")]
mod native;
#[cfg(feature = "window")]
mod surface;
#[cfg(feature = "window")]
pub use surface::{NativeSurface, WindowHost};
#[cfg(test)]
mod tests;

#[cfg(feature = "window")]
pub use native::{Surface, Window, WindowOptions};
mod safe_area;
pub use safe_area::SafeAreaInsets;
use std::collections::{BTreeMap, BTreeSet};

/// SDL_TOUCH_MOUSEID is a full mouse device ID, not a button or flag mask.
pub const TOUCH_MOUSE_ID: u32 = u32::MAX;

#[cfg(any(feature = "window", test))]
fn logical_size<T: TryInto<i32>>(
    [w, h]: [T; 2],
    operation: &'static str,
) -> Result<[i32; 2], crate::Error> {
    match (w.try_into(), h.try_into()) {
        (Ok(w), Ok(h)) if w > 0 && h > 0 => Ok([w, h]),
        _ => Err(crate::Error::Driver {
            operation,
            detail: "expected positive logical size".into(),
        }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub logical: [i32; 2],
    pub pixels: [i32; 2],
    pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mouse {
    Motion {
        delta: [f32; 2],
    },
    Button {
        button: u8,
        down: bool,
        clicks: u8,
    },
    /// Positive right/up, corrected for flipped scroll direction.
    Wheel {
        delta: [f32; 2],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Composition {
    pub text: String,
    /// UTF-8 character positions; -1 denotes unavailable.
    pub start: i32,
    pub length: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Resized([i32; 2]),
    PixelSize([i32; 2]),
    Scale(f32),
    Focus(bool),
    Hidden(bool),
    Occluded(bool),
    Minimized(bool),
    Background(bool),
    /// Process-wide memory pressure. This is not a focus or suspend event.
    LowMemory,
    Close,
    Mouse {
        device: u32,
        position: [f32; 2],
        action: Mouse,
    },
    Touch {
        device: u64,
        finger: u64,
        phase: Phase,
        position: [f32; 2],
        delta: [f32; 2],
        pressure: f32,
    },
    Key {
        device: u32,
        scan: u32,
        key: u32,
        modifiers: u16,
        down: bool,
        repeat: bool,
    },
    Text(String),
    Editing(Composition),
}

impl Event {
    pub fn synthetic_mouse(&self) -> bool {
        matches!(
            self,
            Self::Mouse {
                device: TOUCH_MOUSE_ID,
                ..
            }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    Draw,
    /// Static frame: wait for input or an application deadline.
    Wait,
    /// Hidden, minimized or occluded: throttle even continuous animation.
    Throttle,
    /// Suspend foreground work; keep listening for lifecycle events.
    Pause,
    Close,
}

/// Retained state. Text commits, scroll and relative motion stay in the event
/// for the host to consume once; held inputs are keyed by physical device.
pub struct WindowState {
    pub metrics: Metrics,
    pub cursor: Option<[f32; 2]>,
    pub composition: Option<Composition>,
    focused: bool,
    hidden: bool,
    minimized: bool,
    occluded: bool,
    background: bool,
    close: bool,
    dirty: bool,
    keys: BTreeSet<(u32, u32)>,
    buttons: BTreeSet<(u32, u8)>,
    touches: BTreeMap<(u64, u64), [f32; 2]>,
}

impl WindowState {
    pub fn new(metrics: Metrics, focused: bool, hidden: bool) -> Self {
        Self {
            metrics,
            focused,
            hidden,
            cursor: None,
            composition: None,
            minimized: false,
            occluded: false,
            background: false,
            close: false,
            dirty: true,
            keys: BTreeSet::new(),
            buttons: BTreeSet::new(),
            touches: BTreeMap::new(),
        }
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn key_down(&self, device: u32, scan: u32) -> bool {
        self.keys.contains(&(device, scan))
    }

    pub fn button_down(&self, device: u32, button: u8) -> bool {
        self.buttons.contains(&(device, button))
    }

    pub fn touch(&self, device: u64, finger: u64) -> Option<[f32; 2]> {
        self.touches.get(&(device, finger)).copied()
    }

    pub fn wake(&self, animated: bool) -> Wake {
        if self.close {
            Wake::Close
        } else if self.background {
            Wake::Pause
        } else if self.hidden || self.minimized || self.occluded {
            Wake::Throttle
        } else if self.dirty || animated {
            Wake::Draw
        } else {
            Wake::Wait
        }
    }

    pub fn presented(&mut self) {
        self.dirty = false;
    }

    fn release_inputs(&mut self) {
        self.keys.clear();
        self.buttons.clear();
        self.touches.clear();
        self.cursor = None;
        self.composition = None;
    }

    /// Returns false for touch-generated mouse duplicates, without waking.
    pub fn reduce(&mut self, event: &Event) -> bool {
        if event.synthetic_mouse() {
            return false;
        }
        self.dirty = true;
        let accept =
            self.focused && !self.background && !self.minimized && !self.hidden && !self.close;
        match *event {
            Event::Resized(size) => self.metrics.logical = size,
            Event::PixelSize(size) => self.metrics.pixels = size,
            Event::Scale(scale) => self.metrics.scale = scale,
            Event::Focus(on) => self.focused = on,
            Event::Hidden(on) => self.hidden = on,
            Event::Occluded(on) => self.occluded = on,
            Event::Minimized(on) => self.minimized = on,
            Event::Background(on) => self.background = on,
            Event::Close => self.close = true,
            Event::Key {
                device, scan, down, ..
            } if accept => {
                update(&mut self.keys, (device, scan), down);
            }
            Event::Mouse {
                device,
                position,
                action,
            } => {
                self.cursor = Some(position);
                if let Mouse::Button { button, down, .. } = action
                    && accept
                {
                    update(&mut self.buttons, (device, button), down);
                }
            }
            Event::Touch {
                device,
                finger,
                phase,
                position,
                ..
            } if accept => {
                let id = (device, finger);
                match phase {
                    Phase::Down => {
                        self.touches.insert(id, position);
                    }
                    Phase::Move => {
                        if let Some(point) = self.touches.get_mut(&id) {
                            *point = position;
                        }
                    }
                    Phase::Up | Phase::Cancel => {
                        self.touches.remove(&id);
                    }
                }
            }
            Event::Editing(ref edit) if accept => {
                self.composition = (!edit.text.is_empty()).then(|| edit.clone());
            }
            Event::Text(_) => self.composition = None,
            _ => {}
        }
        if matches!(
            event,
            Event::Focus(false)
                | Event::Background(true)
                | Event::Minimized(true)
                | Event::Hidden(true)
                | Event::Close
        ) {
            self.release_inputs();
        }
        true
    }
}

fn update<T: Ord>(held: &mut BTreeSet<T>, id: T, down: bool) {
    if down {
        held.insert(id);
    } else {
        held.remove(&id);
    }
}
