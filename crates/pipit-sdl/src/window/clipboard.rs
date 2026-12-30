//! Desktop text clipboard. A window proves main-thread video ownership.
use super::Window;
use crate::Error;
use crate::sdl::{checked, failure, success};
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::NonNull;

unsafe extern "C" {
    fn SDL_ClearError() -> bool;
    fn SDL_GetClipboardText() -> *mut c_char;
    fn SDL_SetClipboardText(text: *const c_char) -> bool;
    fn SDL_free(memory: *mut c_void);
}

struct Text(NonNull<c_char>);

impl Drop for Text {
    fn drop(&mut self) {
        // SAFETY: unique allocation returned by SDL_GetClipboardText, including empty strings.
        unsafe { SDL_free(self.0.as_ptr().cast()) }
    }
}

const READ: &str = "read clipboard";
const WRITE: &str = "write clipboard";

fn decode(text: &CStr) -> Result<String, Error> {
    text.to_str().map(String::from).map_err(|e| Error::Driver {
        operation: READ,
        detail: e.to_string(),
    })
}

fn encode(text: &str) -> Result<CString, Error> {
    CString::new(text).map_err(|e| Error::Driver {
        operation: WRITE,
        detail: e.to_string(),
    })
}

impl Window {
    /// Read strict UTF-8. SDL may return an allocated empty string on failure.
    pub fn clipboard_text(&self) -> Result<String, Error> {
        // SAFETY: main thread, live video subsystem. Clear stale diagnostics first.
        let text = unsafe {
            SDL_ClearError();
            Text(checked(SDL_GetClipboardText(), READ)?)
        };
        // SAFETY: SDL owns the allocator; `text` keeps the NUL-terminated copy alive.
        let value = unsafe { CStr::from_ptr(text.0.as_ptr()) };
        if value.is_empty() {
            let error = failure(READ);
            if matches!(&error, Error::Driver { detail, .. } if !detail.is_empty()) {
                return Err(error);
            }
        }
        decode(value)
    }

    /// Replace clipboard text, rejecting interior NULs before touching the clipboard.
    pub fn set_clipboard_text(&self, text: &str) -> Result<(), Error> {
        let text = encode(text)?;
        // SAFETY: main thread; SDL copies this valid C string during the call.
        success(unsafe { SDL_SetClipboardText(text.as_ptr()) }, WRITE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_text_boundary_without_accessing_the_system_clipboard() -> Result<(), Error> {
        assert_eq!(decode(&encode("数值 -1.25")?)?, "数值 -1.25");
        assert_eq!(decode(c"")?, "");
        assert!(decode(c"\xff").is_err());
        assert!(encode("a\0b").is_err());
        Ok(())
    }
}
