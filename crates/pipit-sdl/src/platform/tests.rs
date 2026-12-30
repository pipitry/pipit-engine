use super::*;

#[test]
fn dos_device_names_are_rejected_in_every_component() {
    for key in [
        "console.bin",
        "conin.bin",
        "conout.bin",
        "price$.bin",
        "dir/a$b.pak",
        "com10",
        "com0",
        "lpt0",
        "null.bin",
        "dir/COM1a",
        "a.nul",
        "名称/文件",
    ] {
        assert!(validate_relative_path(key).is_ok(), "{key:?}");
    }
    for key in [
        "NUL",
        "con",
        "CONIN$",
        "conout$",
        "dir/CONIN$",
        "conout$/file",
        "CoNoUt$.bin",
        "CONIN$ .bin",
        "PrN",
        "NUL.bin",
        "NUL .bin",
        "COM1",
        "LPT9.tar.gz",
        "dir/aux.pak",
        "CoM2/file",
        "dir/lPt8  .txt/file",
        "COM¹",
        "com².bin",
        "COM³/a",
        "lpt¹",
        "Lpt²",
        "LPT³",
    ] {
        assert_eq!(
            validate_relative_path(key).err().map(|e| e.kind()),
            Some(io::ErrorKind::InvalidInput),
            "{key:?}"
        );
        #[cfg(feature = "window")]
        for result in [open_asset(key), open_read(key)] {
            assert_eq!(
                result.unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{key:?}"
            );
        }
    }
}

#[cfg(feature = "window")]
#[test]
fn android_entry_reports_both_string_payloads_and_unknown_panics() {
    for (run, expected) in [
        (
            (|| panic!("callback failed")) as fn() -> i32,
            "callback failed",
        ),
        (|| std::panic::panic_any(String::from("owned")), "owned"),
        (|| std::panic::panic_any(7), "non-string panic"),
    ] {
        let mut report = None;
        assert_eq!(guarded_entry(run, |msg| report = Some(msg.to_owned())), 1);
        assert_eq!(report.as_deref(), Some(expected));
    }
    assert_eq!(guarded_entry(|| 42, |_| panic!("unexpected report")), 42);
}

#[cfg(feature = "window")]
#[test]
fn android_entry_contains_panics_even_with_a_panicking_payload() {
    struct PanicsOnDrop;
    impl Drop for PanicsOnDrop {
        fn drop(&mut self) {
            panic!("payload dropped");
        }
    }

    assert_eq!(run_android_entry(|| 42), 42);
    assert_eq!(run_android_entry(|| panic!("callback failed")), 1);
    assert_eq!(run_android_entry(|| std::panic::panic_any(PanicsOnDrop)), 1);
}

#[test]
fn keys_are_checked_before_host_normalization() {
    for key in ["file", "textures/文件.bin", ".index", "a/b..c"] {
        assert!(validate_relative_path(key).is_ok(), "{key:?}");
    }
    for key in [
        "",
        "a\0b",
        "/",
        "/a",
        "a/",
        "a//b",
        ".",
        "..",
        "./a",
        "a/.",
        "a/../b",
        "../a",
        ".. /a",
        "a\\b",
        "C:/a",
        "C:a",
        "file:stream",
        "content://a",
        "\\\\host\\a",
    ] {
        assert_eq!(
            validate_relative_path(key).unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
            "{key:?}"
        );
        #[cfg(feature = "window")]
        assert_eq!(
            open_asset(key).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}

#[test]
fn android_storage_is_owned_and_absolute() {
    let source = std::ffi::CString::new("/data/user/0/app/files").unwrap();
    let owned = storage_path(&source).unwrap();
    drop(source);
    assert_eq!(owned, PathBuf::from("/data/user/0/app/files"));
    for bad in [
        c"",
        c"files",
        c"../dir",
        c"C:\\files",
        c"/data/../files",
        c"/\xff",
    ] {
        assert_eq!(storage_path(bad), Err(PlatformError::InvalidStoragePath));
    }
    #[cfg(not(all(target_os = "android", feature = "window")))]
    assert_eq!(
        android_internal_storage_path(),
        Err(PlatformError::Unsupported)
    );
}

#[cfg(all(
    feature = "window",
    any(target_os = "macos", target_os = "linux", windows)
))]
#[test]
fn relative_file_and_invalid_local_paths() -> io::Result<()> {
    use std::io::Read;

    let mut data = Vec::new();
    open_asset("src/lib.rs")?.read_to_end(&mut data)?;
    assert_eq!(data, std::fs::read("src/lib.rs")?);
    for path in [
        "",
        "a\0b",
        "src/../src/lib.rs",
        "src//lib.rs",
        "./src/lib.rs",
    ] {
        assert_eq!(
            open_read(path).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
    let absolute = std::env::current_dir()?.join("src/../src/lib.rs");
    assert_eq!(
        open_read(absolute).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    Ok(())
}
