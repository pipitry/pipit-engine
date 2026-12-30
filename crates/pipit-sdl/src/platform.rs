//! Portable path checks and platform errors. `window` also enables SDL file I/O
//! and the Android entry macro; neither creates a window nor starts a subsystem.

use std::{fmt, io, path::PathBuf};

#[cfg(all(feature = "window", any(test, target_os = "android")))]
mod diagnostics;
#[cfg(feature = "window")]
mod reader;
#[cfg(all(feature = "window", target_os = "android"))]
pub use diagnostics::{android_startup_stage, report_android_error};
#[cfg(feature = "window")]
pub use reader::{IoReader, open_asset, open_read};
#[cfg(test)]
mod tests;

/// An unavailable platform is distinct from a failed native query.
#[derive(Debug, PartialEq, Eq)]
pub enum PlatformError {
    /// Not Android, or native platform support was not enabled.
    Unsupported,
    /// SDL returned a path that isn't absolute UTF-8.
    InvalidStoragePath,
    /// SDL failed to obtain the application directory.
    Sdl(crate::Error),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => {
                f.write_str("Android storage requires Android and feature `window`")
            }
            Self::InvalidStoragePath => f.write_str("expected an absolute UTF-8 Android path"),
            Self::Sdl(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PlatformError {}

/// Check a portable, slash-separated asset key before any path normalization.
/// Reject drive prefixes, URIs, backslashes, empty and dot components, DOS device
/// names and trailing spaces or dots that Windows could strip. This does not resolve links.
pub fn validate_relative_path(path: &str) -> io::Result<()> {
    if path.contains(['\0', '\\', ':'])
        || path
            .split('/')
            .any(|part| part.is_empty() || part.ends_with(['.', ' ']) || is_dos_device(part))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid relative path",
        ));
    }
    Ok(())
}

fn is_dos_device(part: &str) -> bool {
    // Windows also resolves names like "NUL .bin" and "COM¹.tar.gz" as devices.
    let base = part
        .split_once('.')
        .map_or(part, |(base, _)| base)
        .trim_end_matches(' ');
    if ["CON", "CONIN$", "CONOUT$", "PRN", "AUX", "NUL"]
        .iter()
        .any(|name| base.eq_ignore_ascii_case(name))
    {
        return true;
    }
    let Some((prefix, number)) = base.split_at_checked(3) else {
        return false;
    };
    (prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
        && (matches!(number.as_bytes(), [b'1'..=b'9']) || matches!(number, "¹" | "²" | "³"))
}

#[cfg(any(test, all(feature = "window", target_os = "android")))]
fn storage_path(path: &std::ffi::CStr) -> Result<PathBuf, PlatformError> {
    let path = path
        .to_str()
        .map_err(|_| PlatformError::InvalidStoragePath)?;
    // Apply Android (not the build host's) path syntax in portable tests.
    if !path.starts_with('/') || path.split('/').any(|part| part == "..") {
        return Err(PlatformError::InvalidStoragePath);
    }
    Ok(PathBuf::from(path))
}

// SDL 3.4.22 lazily initializes the internal directory and asset manager.
// Serialize these calls, not operations on independent, already-open streams.
#[cfg(all(feature = "window", target_os = "android"))]
static ANDROID_OPEN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Copy the application's private files directory after SDLActivity has set up
/// JNI. Returns [`PlatformError::Unsupported`] elsewhere or without `window`.
pub fn android_internal_storage_path() -> Result<PathBuf, PlatformError> {
    #[cfg(all(feature = "window", target_os = "android"))]
    {
        unsafe extern "C" {
            fn pipit_android_internal_storage_path() -> *const std::ffi::c_char;
        }
        let _guard = ANDROID_OPEN.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: SDL returns a borrowed, NUL-terminated string or null. Copy it
        // while holding the initialization lock, without freeing SDL memory.
        let path = unsafe { pipit_android_internal_storage_path() };
        if path.is_null() {
            return Err(PlatformError::Sdl(crate::sdl::failure(
                "get internal storage",
            )));
        }
        storage_path(unsafe { std::ffi::CStr::from_ptr(path) })
    }
    #[cfg(not(all(feature = "window", target_os = "android")))]
    Err(PlatformError::Unsupported)
}

#[cfg(all(
    feature = "window",
    any(test, target_os = "android", target_os = "ios")
))]
#[doc(hidden)]
pub fn run_android_entry(run: fn() -> std::ffi::c_int) -> std::ffi::c_int {
    #[cfg(target_os = "android")]
    let report = |message: &str| diagnostics::report("panic", message);
    #[cfg(not(target_os = "android"))]
    let report = |_: &str| {};
    guarded_entry(run, report)
}

#[cfg(all(
    feature = "window",
    any(test, target_os = "android", target_os = "ios")
))]
fn guarded_entry(run: fn() -> i32, on_panic: impl FnOnce(&str)) -> i32 {
    match std::panic::catch_unwind(run) {
        Ok(code) => code,
        Err(payload) => {
            // A user-defined destructor could panic again across SDL_main's C ABI.
            // Leave the payload undropped on this terminal failure path.
            let payload = std::mem::ManuallyDrop::new(payload);
            let message = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("non-string panic");
            on_panic(message);
            1
        }
    }
}

/// Export `int SDL_main(int, char **)` **once in the application's cdylib**.
/// SDLActivity resolves that symbol and calls it through SDL_RunApp on the SDL
/// main thread. SDL owns the arguments and main-ready setup. The Rust callback
/// takes no arguments, returns the exit code, and must finish before shutdown.
/// Unwinding panics are reported to Android and become exit code 1;
/// aborting panics still abort.
/// This macro emits nothing on non-Android targets.
///
/// ```
/// fn run() -> i32 { 0 }
/// pipit_sdl::android_main!(run);
/// ```
#[cfg(feature = "window")]
#[macro_export]
macro_rules! android_main {
    ($entry:path) => {
        #[cfg(target_os = "android")]
        #[unsafe(export_name = "SDL_main")]
        pub extern "C" fn pipit_android_entry(
            _argc: ::std::ffi::c_int,
            _argv: *mut *mut ::std::ffi::c_char,
        ) -> ::std::ffi::c_int {
            $crate::platform::run_android_entry($entry)
        }
    };
}

/// Enter UIKit through SDL's application delegate, before initializing video.
#[cfg(all(feature = "window", target_os = "ios"))]
pub fn run_ios(entry: extern "C" fn(i32, *mut *mut std::ffi::c_char) -> i32) -> i32 {
    use std::ffi::{c_char, c_void};
    unsafe extern "C" {
        fn SDL_RunApp(
            argc: i32,
            argv: *mut *mut c_char,
            main: extern "C" fn(i32, *mut *mut c_char) -> i32,
            reserved: *mut c_void,
        ) -> i32;
        fn _NSGetArgc() -> *const i32;
        fn _NSGetArgv() -> *const *mut *mut c_char;
    }
    // SAFETY: the Darwin process argument vectors live through UIApplicationMain;
    // SDL owns the main-thread callback and requires a null reserved argument.
    unsafe { SDL_RunApp(*_NSGetArgc(), *_NSGetArgv(), entry, std::ptr::null_mut()) }
}
