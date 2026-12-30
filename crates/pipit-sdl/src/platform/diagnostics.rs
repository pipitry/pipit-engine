use std::{
    ffi::{CStr, CString},
    path::PathBuf,
};

thread_local! {
    static STAGE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

/// Mark a step on SDLThread. Only pass fixed, non-sensitive labels, never
/// application data. The label survives unwinding to the SDL_main boundary.
pub fn android_startup_stage(stage: &'static str) {
    STAGE.set(stage);
    #[cfg(target_os = "android")]
    if let Ok(text) = CString::new(stage) {
        logcat(4, &text); // ANDROID_LOG_INFO
    }
}

/// Report an application or first-presentation error on SDLThread after JNI setup.
/// Pass only diagnostic text, never environment variables or credentials.
#[cfg(target_os = "android")]
pub fn report_android_error(message: &str) {
    report("error", message);
}

#[cfg(target_os = "android")]
pub(super) fn report(kind: &str, message: &str) {
    emit(
        kind,
        message,
        |text| logcat(6, text), // ANDROID_LOG_ERROR
        || super::android_internal_storage_path().ok(),
    );
}

#[cfg(target_os = "android")]
fn logcat(priority: i32, text: &CStr) {
    use std::ffi::{c_char, c_int};
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    // SAFETY: two live C strings, no printf formatting.
    unsafe { __android_log_write(priority, c"Pipit".as_ptr(), text.as_ptr()) };
}

// Never persist arbitrary driver text, paths, arguments or panic payloads.
// Even a message containing a known operation contributes no bytes to disk.
fn summary(message: &str) -> String {
    let operation = [
        "internal storage",
        "initialize SDL",
        "create window",
        "query display scale",
        "create GPU device",
        "claim GPU window",
        "create compute pipeline",
        "create graphics pipeline",
        "create transfer buffer",
        "map transfer buffer",
        "create 2D texture",
        "create graphics buffer",
        "create sampler",
        "acquire swapchain",
        "frame transfer capacity exceeded",
        "Android Vulkan requires SPIR-V",
        "assertion failed",
        "index out of bounds",
        "called `Result::unwrap()` on an `Err` value",
        "called `Option::unwrap()` on a `None` value",
        "non-string panic",
        "shader",
        "native host",
        "I/O error",
        "render",
    ]
    .into_iter()
    .find(|operation| message.contains(operation))
    .unwrap_or("unknown");
    // SDL 3.4.22 uses these literal VkResult names in SDL_GetError().
    let cause = [
        "requires the SDL main thread",
        "No supported SDL_GPU backend found!",
        "Could not fetch native window",
        "SDL event ABI mismatch",
        "VK_ERROR_OUT_OF_HOST_MEMORY",
        "VK_ERROR_OUT_OF_DEVICE_MEMORY",
        "VK_ERROR_INITIALIZATION_FAILED",
        "VK_ERROR_FEATURE_NOT_PRESENT",
        "VK_ERROR_EXTENSION_NOT_PRESENT",
        "VK_ERROR_INCOMPATIBLE_DRIVER",
        "VK_ERROR_DEVICE_LOST",
        "VK_ERROR_OUT_OF_DATE_KHR",
        "VK_ERROR_SURFACE_LOST_KHR",
        "VK_ERROR_NATIVE_WINDOW_IN_USE_KHR",
        "VK_ERROR_TOO_MANY_OBJECTS",
        "VK_ERROR_OUT_OF_POOL_MEMORY",
        "VK_ERROR_FRAGMENTED_POOL",
        "Unhandled VkResult!",
    ]
    .into_iter()
    .find(|cause| message.contains(cause));
    match cause {
        Some(cause) => format!("{operation}: {cause}"),
        None => operation.to_owned(),
    }
}

fn emit(
    kind: &str,
    message: &str,
    log: impl FnOnce(&CStr),
    directory: impl FnOnce() -> Option<PathBuf>,
) {
    let message = &message[..message.floor_char_boundary(2000)];
    let line = message.lines().next().unwrap_or_default();
    let summary = summary(line);
    let stage = STAGE.get();
    let prefix = if stage.is_empty() {
        kind.to_owned()
    } else {
        format!("{kind} [{stage}]")
    };
    let lower = line.to_ascii_lowercase();
    let detail = if [
        "=",
        "token",
        "secret",
        "password",
        "bearer ",
        "authorization",
        "api_key",
    ]
    .iter()
    .any(|key| lower.contains(key))
    {
        &summary
    } else {
        line
    };
    if let Ok(text) = CString::new(format!("{prefix}: {}", detail.replace('\0', " "))) {
        log(&text);
    }
    if let Some(dir) = directory() {
        let _ = std::fs::write(dir.join("last-error.log"), format!("{prefix}: {summary}\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_failure_preserves_stage_and_safe_driver_cause_in_both_sinks() {
        let dir = std::env::temp_dir().join(format!("pipit-cause-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        android_startup_stage("warmup");
        let path = dir.join("last-error.log");
        let mut logged = String::new();
        emit(
            "error",
            "render: create transfer buffer: vkMapMemory VK_ERROR_OUT_OF_DEVICE_MEMORY",
            |text| logged = text.to_str().unwrap().to_owned(),
            || Some(dir.clone()),
        );
        let saved = std::fs::read_to_string(&path).unwrap();
        android_startup_stage("first frame");
        emit(
            "panic",
            "index out of bounds: token=private",
            |_| {},
            || Some(dir.clone()),
        );
        let panic = std::fs::read_to_string(&path).unwrap();
        android_startup_stage("");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        for text in [logged, saved] {
            assert!(text.contains("warmup"), "{text}");
            assert!(text.contains("create transfer buffer"));
            assert!(text.contains("VK_ERROR_OUT_OF_DEVICE_MEMORY"));
        }
        assert_eq!(panic, "panic [first frame]: index out of bounds\n");
    }

    #[test]
    fn error_reaches_logcat_before_storage_and_only_a_summary_is_persisted() {
        let dir = std::env::temp_dir().join(format!("pipit-android-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let seen = std::cell::Cell::new(false);
        emit(
            "error",
            "render: create GPU device: unsupported GPU\nSECRET=private",
            |line| {
                assert_eq!(line, c"error: render: create GPU device: unsupported GPU");
                seen.set(true);
            },
            || {
                assert!(seen.get());
                Some(dir.clone())
            },
        );
        assert!(seen.get());
        let path = dir.join("last-error.log");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "error: create GPU device\n"
        );
        emit(
            "panic",
            "token=private",
            |line| assert_eq!(line, c"panic: unknown"),
            || Some(dir.clone()),
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "panic: unknown\n");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn unavailable_storage_does_not_silence_or_break_logcat() {
        let mut seen = false;
        emit(
            "panic",
            &"启动\0".repeat(4096),
            |line| {
                assert!(line.to_str().unwrap().starts_with("panic: 启动"));
                assert!(line.to_bytes().len() <= 2048);
                seen = true;
            },
            || None,
        );
        assert!(seen);
    }
}
