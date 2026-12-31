//! Balance the host's SDL references without taking over process shutdown.
use crate::Error;
use std::ffi::{CStr, c_char};
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Mutex;

unsafe extern "C" {
    fn pipit_error() -> *const c_char;
    fn SDL_IsMainThread() -> bool;
    #[cfg(target_vendor = "apple")]
    fn pthread_main_np() -> std::ffi::c_int;
    #[cfg(target_os = "android")]
    fn pipit_android_without_events() -> bool;
    fn pipit_start(audio: bool) -> bool;
    fn pipit_stop(audio: bool);
}

pub(crate) fn failure(operation: &'static str) -> Error {
    // SAFETY: SDL_GetError returns a non-null thread-local C string. Copy
    // immediately, before any cleanup call can replace the diagnostic.
    let message = unsafe { CStr::from_ptr(pipit_error()) };
    Error::Driver {
        operation,
        detail: message.to_string_lossy().into_owned(),
    }
}

pub(crate) fn checked<T>(raw: *mut T, operation: &'static str) -> Result<NonNull<T>, Error> {
    NonNull::new(raw).ok_or_else(|| failure(operation))
}

pub(crate) fn success(ok: bool, operation: &'static str) -> Result<(), Error> {
    ok.then_some(()).ok_or_else(|| failure(operation))
}

// One SDL reference per live subsystem, including nested video owners. Serialize
// first use as well: non-Apple platforms can establish the main thread here.
static USERS: Mutex<[usize; 2]> = Mutex::new([0; 2]);

fn permits_start(users: [usize; 2], main: bool, android_without_events: bool) -> bool {
    // SDLActivity calls SetMainReady on the Java UI thread, not SDLThread.
    // Only before the first event owner may SDLThread override that initial ID.
    main || (users == [0, 0] && android_without_events)
}

pub(crate) fn on_main_thread() -> bool {
    // SDL 3.4.22 returns true on *any* thread before it has recorded an ID.
    #[cfg(target_vendor = "apple")]
    // SAFETY: Darwin's predicate takes no arguments and is thread-safe.
    if unsafe { pthread_main_np() } == 0 {
        return false;
    }
    // SAFETY: SDL permits this check on any thread, even before startup.
    unsafe { SDL_IsMainThread() }
}

pub(crate) struct Subsystem {
    audio: bool,
    _main: PhantomData<Rc<()>>,
}

impl Subsystem {
    #[cfg(any(feature = "gpu", feature = "window"))]
    pub(crate) fn video() -> Result<Self, Error> {
        Self::start(false)
    }

    #[cfg(feature = "audio")]
    pub(crate) fn audio() -> Result<Self, Error> {
        Self::start(true)
    }

    fn start(audio: bool) -> Result<Self, Error> {
        let mut users = USERS.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(target_os = "android")]
        // SAFETY: query under the same lock as init and quit.
        let bootstrap = unsafe { pipit_android_without_events() };
        #[cfg(not(target_os = "android"))]
        let bootstrap = false;
        if !permits_start(*users, on_main_thread(), bootstrap) {
            return Err(Error::Driver {
                operation: "initialize SDL",
                detail: "requires the SDL main thread".into(),
            });
        }
        let count = &mut users[audio as usize];
        if *count == 0 {
            // SAFETY: init establishes the event (audio) or video thread before
            // unlocking. SDL_IsMainThread checks those IDs ahead of SetMainReady.
            success(unsafe { pipit_start(audio) }, "initialize SDL subsystem")?;
        }
        *count += 1;
        Ok(Self {
            audio,
            _main: PhantomData,
        })
    }
}

impl Drop for Subsystem {
    fn drop(&mut self) {
        let mut users = USERS.lock().unwrap_or_else(|e| e.into_inner());
        let count = &mut users[self.audio as usize];
        *count -= 1;
        if *count == 0 {
            // SAFETY: !Send, last local owner; release exactly our one reference.
            unsafe { pipit_stop(self.audio) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_sdl_thread_can_establish_either_subsystem_but_not_steal_one() {
        // JNI has called SetMainReady on the UI thread; no events yet.
        assert!(permits_start([0, 0], false, true));
        // A foreign event owner or a non-Android host must still be respected.
        assert!(!permits_start([0, 0], false, false));
        for users in [[1, 0], [0, 1], [2, 1]] {
            assert!(permits_start(users, true, false));
            assert!(!permits_start(users, false, false));
            assert!(!permits_start(users, false, true));
        }
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn apple_worker_cannot_become_the_first_owner() {
        assert!(!on_main_thread());
    }
}
