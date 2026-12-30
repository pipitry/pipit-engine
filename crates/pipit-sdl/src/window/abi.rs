//! SDL_events.h subset. Only the active union arm is ever read. The native
//! constructor checks tags and offsets against the installed C headers.
use std::ffi::c_char;
use std::mem::offset_of;

pub const QUIT: u32 = 0x100;
pub const TERMINATING: u32 = 0x101;
pub const WILL_BACKGROUND: u32 = 0x103;
pub const BACKGROUND: u32 = 0x104;
pub const FOREGROUND: u32 = 0x106;
pub const SHOWN: u32 = 0x202;
pub const HIDDEN: u32 = 0x203;
pub const EXPOSED: u32 = 0x204;
pub const RESIZED: u32 = 0x206;
pub const PIXELS: u32 = 0x207;
pub const MINIMIZED: u32 = 0x209;
pub const MAXIMIZED: u32 = 0x20a;
pub const RESTORED: u32 = 0x20b;
pub const FOCUS_GAINED: u32 = 0x20e;
pub const FOCUS_LOST: u32 = 0x20f;
pub const CLOSE: u32 = 0x210;
pub const DISPLAY: u32 = 0x213;
pub const SCALE: u32 = 0x214;
pub const SAFE_AREA: u32 = 0x215;
pub const OCCLUDED: u32 = 0x216;
pub const KEY_DOWN: u32 = 0x300;
pub const KEY_UP: u32 = 0x301;
pub const EDITING: u32 = 0x302;
pub const TEXT: u32 = 0x303;
pub const MOTION: u32 = 0x400;
pub const BUTTON_DOWN: u32 = 0x401;
pub const BUTTON_UP: u32 = 0x402;
pub const WHEEL: u32 = 0x403;
pub const DOWN: u32 = 0x700;
pub const UP: u32 = 0x701;
pub const MOVE: u32 = 0x702;
pub const CANCEL: u32 = 0x703;
pub const FLIPPED: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Header {
    pub kind: u32,
    pub reserved: u32,
    pub timestamp: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WindowEvent {
    pub header: Header,
    pub window: u32,
    pub size: [i32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Key {
    pub header: Header,
    pub window: u32,
    pub which: u32,
    pub scan: u32,
    pub key: u32,
    pub modifiers: u16,
    pub raw: u16,
    pub down: u8,
    pub repeat: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Text {
    pub header: Header,
    pub window: u32,
    pub text: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Edit {
    pub input: Text,
    pub start: i32,
    pub length: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Motion {
    pub header: Header,
    pub window: u32,
    pub which: u32,
    pub state: u32,
    pub position: [f32; 2],
    pub delta: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Button {
    pub header: Header,
    pub window: u32,
    pub which: u32,
    pub button: u8,
    pub down: u8,
    pub clicks: u8,
    pub padding: u8,
    pub position: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Wheel {
    pub header: Header,
    pub window: u32,
    pub which: u32,
    pub delta: [f32; 2],
    pub direction: u32,
    pub position: [f32; 2],
    pub ticks: [i32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Finger {
    pub header: Header,
    pub device: u64,
    pub finger: u64,
    pub position: [f32; 2],
    pub delta: [f32; 2],
    pub pressure: f32,
    pub window: u32,
}

#[repr(C)]
pub union Raw {
    pub bytes: [u8; 128],
    pub kind: u32,
    pub window: WindowEvent,
    pub key: Key,
    pub edit: Edit,
    pub text: Text,
    pub motion: Motion,
    pub button: Button,
    pub wheel: Wheel,
    pub touch: Finger,
}

unsafe extern "C" {
    fn pipit_event_abi(values: *const usize, count: usize) -> bool;
}

pub fn compatible(touch_mouse: u32) -> bool {
    let values = [
        QUIT as usize,
        TERMINATING as usize,
        WILL_BACKGROUND as usize,
        BACKGROUND as usize,
        FOREGROUND as usize,
        SHOWN as usize,
        HIDDEN as usize,
        EXPOSED as usize,
        RESIZED as usize,
        PIXELS as usize,
        MINIMIZED as usize,
        MAXIMIZED as usize,
        RESTORED as usize,
        FOCUS_GAINED as usize,
        FOCUS_LOST as usize,
        CLOSE as usize,
        DISPLAY as usize,
        SCALE as usize,
        SAFE_AREA as usize,
        OCCLUDED as usize,
        KEY_DOWN as usize,
        KEY_UP as usize,
        EDITING as usize,
        TEXT as usize,
        MOTION as usize,
        BUTTON_DOWN as usize,
        BUTTON_UP as usize,
        WHEEL as usize,
        DOWN as usize,
        UP as usize,
        MOVE as usize,
        CANCEL as usize,
        FLIPPED as usize,
        touch_mouse as usize,
        size_of::<Raw>(),
        align_of::<Raw>(),
        size_of::<Header>(),
        offset_of!(WindowEvent, window),
        offset_of!(WindowEvent, size),
        offset_of!(Key, window),
        offset_of!(Key, which),
        offset_of!(Key, scan),
        offset_of!(Key, key),
        offset_of!(Key, modifiers),
        offset_of!(Key, repeat),
        offset_of!(Text, window),
        offset_of!(Text, text),
        offset_of!(Edit, input.window),
        offset_of!(Edit, input.text),
        offset_of!(Edit, start),
        offset_of!(Edit, length),
        size_of::<Motion>(),
        offset_of!(Motion, window),
        offset_of!(Motion, which),
        offset_of!(Motion, position),
        offset_of!(Motion, delta),
        size_of::<Button>(),
        offset_of!(Button, window),
        offset_of!(Button, which),
        offset_of!(Button, button),
        offset_of!(Button, clicks),
        offset_of!(Button, position),
        size_of::<Wheel>(),
        offset_of!(Wheel, window),
        offset_of!(Wheel, which),
        offset_of!(Wheel, delta),
        offset_of!(Wheel, direction),
        offset_of!(Wheel, position),
        offset_of!(Wheel, ticks),
        size_of::<Finger>(),
        offset_of!(Finger, device),
        offset_of!(Finger, finger),
        offset_of!(Finger, position),
        offset_of!(Finger, delta),
        offset_of!(Finger, pressure),
        offset_of!(Finger, window),
    ];
    // SAFETY: C only compares `count` words before returning.
    unsafe { pipit_event_abi(values.as_ptr(), values.len()) }
}
