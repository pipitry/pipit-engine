//! Persist names, never enum discriminants or platform integers.
macro_rules! keys {
    ($($key:ident = $scan:literal,)+ ; $($other:ident),+ $(,)?) => {
        /// Physical key, independent of the active text layout.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum KeyCode { $($key,)+ $($other),+ }

        impl KeyCode {
            /// Navigation/cancel keys are reserved independently of gameplay bindings.
            pub const BACK: [Self; 2] = [Self::Escape, Self::BrowserBack];
            pub const ALL: &'static [Self] = &[$(Self::$key,)+ $(Self::$other),+];

            pub const fn as_stable_name(&self) -> &'static str {
                match self {
                    $(Self::$key => stringify!($key),)+
                    $(Self::$other => stringify!($other),)+
                }
            }
            pub fn from_stable_name(name: &str) -> Option<Self> {
                match name {
                    $(stringify!($key) => Some(Self::$key),)+
                    $(stringify!($other) => Some(Self::$other),)+
                    _ => None,
                }
            }
            pub const fn from_sdl_scancode(scan: u32) -> Option<Self> {
                match scan { $($scan => Some(Self::$key),)+ _ => None }
            }
            /// None if SDL3 has no distinct physical code for this binding.
            pub const fn to_sdl_scancode(self) -> Option<u32> {
                match self {
                    $(Self::$key => Some($scan),)+
                    $(Self::$other)|+ => None,
                }
            }
        }
    };
}

keys! {
    KeyA=4, KeyB=5, KeyC=6, KeyD=7, KeyE=8, KeyF=9, KeyG=10, KeyH=11,
    KeyI=12, KeyJ=13, KeyK=14, KeyL=15, KeyM=16, KeyN=17, KeyO=18, KeyP=19,
    KeyQ=20, KeyR=21, KeyS=22, KeyT=23, KeyU=24, KeyV=25, KeyW=26, KeyX=27,
    KeyY=28, KeyZ=29,
    Digit1=30, Digit2=31, Digit3=32, Digit4=33, Digit5=34, Digit6=35,
    Digit7=36, Digit8=37, Digit9=38, Digit0=39,
    Enter=40, Escape=41, Backspace=42, Tab=43, Space=44, Minus=45, Equal=46,
    BracketLeft=47, BracketRight=48, Backslash=49, IntlHash=50, Semicolon=51,
    Quote=52, Backquote=53, Comma=54, Period=55, Slash=56, CapsLock=57,
    F1=58, F2=59, F3=60, F4=61, F5=62, F6=63, F7=64, F8=65, F9=66,
    F10=67, F11=68, F12=69, PrintScreen=70, ScrollLock=71, Pause=72,
    Insert=73, Home=74, PageUp=75, Delete=76, End=77, PageDown=78,
    ArrowRight=79, ArrowLeft=80, ArrowDown=81, ArrowUp=82, NumLock=83,
    NumpadDivide=84, NumpadMultiply=85, NumpadSubtract=86, NumpadAdd=87, NumpadEnter=88,
    Numpad1=89, Numpad2=90, Numpad3=91, Numpad4=92, Numpad5=93, Numpad6=94,
    Numpad7=95, Numpad8=96, Numpad9=97, Numpad0=98, NumpadDecimal=99,
    IntlBackslash=100, ContextMenu=101, Power=102, NumpadEqual=103,
    F13=104, F14=105, F15=106, F16=107, F17=108, F18=109,
    F19=110, F20=111, F21=112, F22=113, F23=114, F24=115,
    Execute=116, Help=117, Menu=118, Select=119, Stop=120, Again=121, Undo=122,
    Cut=123, Copy=124, Paste=125, Find=126, AudioVolumeMute=127, AudioVolumeUp=128,
    AudioVolumeDown=129, NumpadComma=133, IntlRo=135, KanaMode=136, IntlYen=137,
    Convert=138, NonConvert=139, Lang1=144, Lang2=145, Lang3=146, Lang4=147, Lang5=148,
    NumpadParenLeft=182, NumpadParenRight=183, NumpadBackspace=187,
    NumpadHash=204, NumpadMemoryStore=208, NumpadMemoryRecall=209,
    NumpadMemoryClear=210, NumpadMemoryAdd=211, NumpadMemorySubtract=212,
    NumpadClear=216, NumpadClearEntry=217,
    ControlLeft=224, ShiftLeft=225, AltLeft=226, SuperLeft=227,
    ControlRight=228, ShiftRight=229, AltRight=230, SuperRight=231,
    Sleep=258, WakeUp=259, MediaTrackNext=267, MediaTrackPrevious=268,
    MediaStop=269, Eject=270, MediaPlayPause=271, MediaSelect=272,
    Open=274, Props=279, BrowserSearch=280, BrowserHome=281, BrowserBack=282,
    BrowserForward=283, BrowserStop=284, BrowserRefresh=285, BrowserFavorites=286,
    ;
    // Do not alias Multiply, GUI, LANG3/4 or other existing SDL positions.
    NumpadStar, Fn, FnLock, LaunchApp1, LaunchApp2, LaunchMail,
    Meta, Hyper, Turbo, Abort, Resume, Suspend, Hiragana, Katakana,
    F25, F26, F27, F28, F29, F30, F31, F32, F33, F34, F35,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Other(u16),
}

impl MouseButton {
    pub const fn from_sdl_button(button: u8) -> Self {
        match button {
            1 => Self::Left,
            2 => Self::Middle,
            3 => Self::Right,
            4 => Self::Back,
            5 => Self::Forward,
            n => Self::Other(n as u16),
        }
    }

    /// Custom IDs that would alias a named button cannot be sent via SDL.
    pub const fn to_sdl_button(self) -> Option<u8> {
        Some(match self {
            Self::Left => 1,
            Self::Middle => 2,
            Self::Right => 3,
            Self::Back => 4,
            Self::Forward => 5,
            Self::Other(n @ (0 | 6..=255)) => n as u8,
            Self::Other(_) => return None,
        })
    }

    pub fn as_stable_name(&self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Middle => "Middle",
            Self::Back => "Back",
            Self::Forward => "Forward",
            Self::Other(n) => other_name(*n),
        }
    }

    pub fn from_stable_name(name: &str) -> Option<Self> {
        Some(match name {
            "Left" => Self::Left,
            "Right" => Self::Right,
            "Middle" => Self::Middle,
            "Back" => Self::Back,
            "Forward" => Self::Forward,
            _ => {
                let id = name
                    .strip_prefix("Other(")?
                    .strip_suffix(')')?
                    .parse()
                    .ok()?;
                return (name == other_name(id)).then_some(Self::Other(id));
            }
        })
    }
}

// A borrowed static name must also round-trip all 65536 custom IDs. Build
// ASCII at compile time instead of allocating/leaking interned strings.
fn other_name(id: u16) -> &'static str {
    static NAMES: [[u8; 12]; 65536] = {
        let mut names = [*b"Other(00000)"; 65536];
        let mut i = 0;
        while i < names.len() {
            let mut n = i;
            let mut at = 11;
            loop {
                at -= 1;
                names[i][at] += (n % 10) as u8;
                n /= 10;
                if n == 0 {
                    break;
                }
            }
            let mut prefix = 0;
            while prefix < 6 {
                names[i][at - 6 + prefix] = b"Other("[prefix];
                prefix += 1;
            }
            i += 1;
        }
        names
    };
    let digits = id.checked_ilog10().unwrap_or(0) as usize + 1;
    str::from_utf8(&NAMES[id as usize][5 - digits..]).unwrap()
}
