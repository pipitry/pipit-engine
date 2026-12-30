//! Single-window, fixed-capacity state. Consume events in delivery order.
#![forbid(unsafe_code)]
mod codes;
#[cfg(test)]
mod tests;

use crate::{Composition, Event, Metrics, Mouse, Phase};
pub use codes::{KeyCode, MouseButton};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Key(KeyCode),
    Mouse(MouseButton),
}
impl From<KeyCode> for Button {
    fn from(key: KeyCode) -> Self {
        Self::Key(key)
    }
}
impl From<MouseButton> for Button {
    fn from(button: MouseButton) -> Self {
        Self::Mouse(button)
    }
}

impl Button {
    // Use dense internal key ordinals, not platform scancodes, for the bitset.
    fn index(self) -> Option<usize> {
        match self {
            Self::Key(key) => Some(key as usize),
            Self::Mouse(button) => Some(KeyCode::ALL.len() + usize::from(button.to_sdl_button()?)),
        }
    }
}

const WORDS: usize = (KeyCode::ALL.len() + 256).div_ceil(64);
#[derive(Default)]
#[cfg_attr(test, derive(Clone, PartialEq))]
struct Bits([u64; WORDS]);
impl Bits {
    fn has(&self, i: usize) -> bool {
        self.0[i / 64] & (1 << (i % 64)) != 0
    }
    fn insert(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }
}

/// Only the live prefix is searched. Removal does not preserve ordering.
#[cfg_attr(test, derive(Clone, PartialEq))]
struct Active<T, const N: usize> {
    data: [T; N],
    len: usize,
}
impl<T: Default + Copy, const N: usize> Default for Active<T, N> {
    fn default() -> Self {
        Self {
            data: [T::default(); N],
            len: 0,
        }
    }
}
impl<T: Copy, const N: usize> Active<T, N> {
    fn slice(&self) -> &[T] {
        &self.data[..self.len]
    }
    fn push(&mut self, value: T) -> bool {
        if self.len == N {
            return false;
        }
        self.data[self.len] = value;
        self.len += 1;
        true
    }
    fn remove(&mut self, index: usize) {
        self.len -= 1;
        self.data[index] = self.data[self.len];
    }
}

#[derive(Default)]
#[cfg_attr(test, derive(Clone, PartialEq))]
struct Buttons {
    held: Active<(u32, u16), 512>,
    pressed: Bits,
    down: Bits,
    up: Bits,
}
impl Buttons {
    fn update(&mut self, device: u32, button: Button, down: bool) -> bool {
        let Some(i) = button.index() else {
            return false;
        };
        const { assert!(WORDS * 64 <= u16::MAX as usize) };
        let id = (device, i as u16);
        let held = self.held.slice().iter().position(|&pair| pair == id);
        match (held, down) {
            (None, true) => {
                if !self.held.push(id) {
                    return false;
                }
                if !self.pressed.has(i) {
                    self.pressed.insert(i);
                    self.down.insert(i);
                }
            }
            (Some(at), false) => {
                self.held.remove(at);
                if !self.held.slice().iter().any(|&(_, code)| code == id.1) {
                    self.pressed.0[i / 64] &= !(1 << (i % 64));
                    self.up.insert(i);
                }
            }
            _ => {}
        }
        true
    }

    fn release_all(&mut self) {
        for (up, held) in self.up.0.iter_mut().zip(self.pressed.0) {
            *up |= held;
        }
        self.held.len = 0;
        self.pressed = Bits::default();
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    pub device: u64,
    pub finger: u64,
    /// Normalized to the window extent.
    pub position: [f32; 2],
    pub pressure: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preedit<'a> {
    pub text: &'a str,
    pub start: i32,
    pub length: i32,
}

#[cfg_attr(test, derive(Clone, PartialEq))]
struct Text {
    bytes: [u8; 1024],
    len: usize,
}
impl Text {
    fn empty() -> Self {
        Self {
            bytes: [0; 1024],
            len: 0,
        }
    }
    fn write(&mut self, offset: usize, text: &str) -> bool {
        let Some(space) = self.bytes[offset..].get_mut(..text.len()) else {
            return false;
        };
        space.copy_from_slice(text.as_bytes());
        self.len = offset + text.len();
        true
    }
    fn get(&self) -> &str {
        str::from_utf8(&self.bytes[..self.len]).unwrap()
    }
}

/// Aggregates physical devices: the first down and last up generate edges.
/// Capacity: 512 device/button pairs, 32 contacts, 1024 UTF-8 bytes each for
/// composition and frame commits. Overflow rejects a whole update, not bytes.
#[cfg_attr(test, derive(Clone, PartialEq))]
pub struct InputSnapshot {
    metrics: Metrics,
    focused: bool,
    lost: bool,
    gained: bool,
    hidden: bool,
    background: bool,
    minimized: bool,
    closed: bool,
    buttons: Buttons,
    cursor: Option<[f32; 2]>,
    wheel: [f32; 2],
    touches: Active<Touch, 32>,
    composition: Text,
    selection: [i32; 2],
    commit: Text,
    overflow: bool,
}

impl InputSnapshot {
    pub fn new(metrics: Metrics, focused: bool) -> Self {
        Self {
            metrics,
            focused,
            lost: false,
            gained: false,
            hidden: false,
            background: false,
            minimized: false,
            closed: false,
            buttons: Buttons::default(),
            cursor: None,
            wheel: [0.; 2],
            touches: Active::default(),
            composition: Text::empty(),
            selection: [-1; 2],
            commit: Text::empty(),
            overflow: false,
        }
    }

    pub fn begin_frame(&mut self) {
        self.lost = false;
        self.gained = false;
        self.buttons.down = Bits::default();
        self.buttons.up = Bits::default();
        self.wheel = [0.; 2];
        self.commit.len = 0;
        self.overflow = false;
    }

    pub fn pressed(&self, button: impl Into<Button>) -> bool {
        button
            .into()
            .index()
            .is_some_and(|i| self.buttons.pressed.has(i))
    }
    pub fn back_pressed(&self) -> bool {
        KeyCode::BACK.into_iter().any(|k| self.just_pressed(k))
    }
    pub fn just_pressed(&self, button: impl Into<Button>) -> bool {
        button
            .into()
            .index()
            .is_some_and(|i| self.buttons.down.has(i))
    }
    pub fn just_released(&self, button: impl Into<Button>) -> bool {
        button
            .into()
            .index()
            .is_some_and(|i| self.buttons.up.has(i))
    }
    pub fn focus_lost_this_frame(&self) -> bool {
        self.lost
    }
    pub fn focus_gained_this_frame(&self) -> bool {
        self.gained
    }
    pub fn has_focus(&self) -> bool {
        self.focused
    }
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }
    pub fn cursor_logical(&self) -> Option<[f32; 2]> {
        self.cursor
    }
    pub fn cursor_physical(&self) -> Option<[f32; 2]> {
        let cursor = self.cursor?;
        let Metrics {
            logical, pixels, ..
        } = self.metrics;
        if logical.into_iter().chain(pixels).any(|n| n <= 0) {
            return None;
        }
        Some(std::array::from_fn(|i| {
            cursor[i] * pixels[i] as f32 / logical[i] as f32
        }))
    }
    pub fn wheel_delta(&self) -> [f32; 2] {
        self.wheel
    }
    pub fn touches(&self) -> &[Touch] {
        self.touches.slice()
    }
    pub fn preedit(&self) -> Option<Preedit<'_>> {
        let [start, length] = self.selection;
        (self.composition.len != 0).then(|| Preedit {
            text: self.composition.get(),
            start,
            length,
        })
    }
    pub fn committed_text(&self) -> &str {
        self.commit.get()
    }
    pub fn overflowed(&self) -> bool {
        self.overflow
    }

    fn touch(&mut self, phase: Phase, point: Touch) -> bool {
        let found = self
            .touches()
            .iter()
            .position(|t| (t.device, t.finger) == (point.device, point.finger));
        match (found, phase) {
            (None, Phase::Down) => return self.touches.push(point),
            (Some(i), Phase::Down | Phase::Move) => self.touches.data[i] = point,
            (Some(i), Phase::Up | Phase::Cancel) => self.touches.remove(i),
            _ => {}
        }
        true
    }

    fn enabled(&self) -> bool {
        self.focused && !self.hidden && !self.background && !self.minimized && !self.closed
    }

    fn edit(&mut self, edit: &Composition) -> bool {
        // SDL reports character offsets (not bytes) and -1 for unavailable fields.
        if edit.text.len() > self.composition.bytes.len()
            || edit.start < -1
            || edit.length < -1
            || edit.start.max(0) as usize + edit.length.max(0) as usize > edit.text.chars().count()
        {
            return false;
        }
        self.selection = [edit.start, edit.length];
        self.composition.write(0, &edit.text)
    }

    /// Feed a borrowed SDL event. Returns false on filtered input or overflow.
    /// Neither loss nor gain is inferred from the final focus value.
    pub fn reduce(&mut self, event: &Event) -> bool {
        if event.synthetic_mouse() {
            return false;
        }
        let accepted = match *event {
            Event::Resized(size) => {
                self.metrics.logical = size;
                true
            }
            Event::PixelSize(size) => {
                self.metrics.pixels = size;
                true
            }
            Event::Scale(scale) => {
                self.metrics.scale = scale;
                true
            }
            Event::Focus(on) => {
                self.lost |= self.focused && !on;
                self.gained |= !self.focused && on;
                self.focused = on;
                true
            }
            Event::Hidden(on) => {
                self.hidden = on;
                true
            }
            Event::Minimized(on) => {
                self.minimized = on;
                true
            }
            Event::Background(on) => {
                self.background = on;
                true
            }
            Event::Close => {
                self.closed = true;
                true
            }
            Event::Occluded(_) | Event::LowMemory => true,
            _ if !self.enabled() => return false,
            Event::Key {
                device,
                scan,
                down,
                repeat,
                ..
            } => {
                let Some(key) = KeyCode::from_sdl_scancode(scan) else {
                    return false;
                };
                (repeat && down) || self.buttons.update(device, key.into(), down)
            }
            Event::Mouse {
                device,
                position,
                action,
            } => {
                let accepted = match action {
                    Mouse::Button { button, down, .. } => {
                        let key = MouseButton::from_sdl_button(button);
                        self.buttons.update(device, key.into(), down)
                    }
                    Mouse::Wheel { delta } => {
                        self.wheel[0] += delta[0];
                        self.wheel[1] += delta[1];
                        true
                    }
                    Mouse::Motion { .. } => true,
                };
                if accepted {
                    self.cursor = Some(position);
                }
                accepted
            }
            Event::Touch {
                device,
                finger,
                phase,
                position,
                pressure,
                ..
            } => self.touch(
                phase,
                Touch {
                    device,
                    finger,
                    position,
                    pressure,
                },
            ),
            Event::Editing(ref edit) => self.edit(edit),
            Event::Text(ref text) => {
                let accepted = self.commit.write(self.commit.len, text);
                if accepted {
                    self.composition.len = 0;
                }
                accepted
            }
        };
        if !self.enabled() {
            self.buttons.release_all();
            self.touches.len = 0;
            self.composition.len = 0;
            self.cursor = None;
        }
        self.overflow |= !accepted;
        accepted
    }
}
