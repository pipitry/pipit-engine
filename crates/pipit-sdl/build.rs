#[cfg(any(feature = "gpu", feature = "audio", feature = "window"))]
fn sdl_dir(
    key: &str,
    variable: &str,
    directory: &str,
    files: &[&str],
) -> Option<std::path::PathBuf> {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo::rerun-if-env-changed={key}");
    if let Some(path) = env::var_os(key) {
        return Some(path.into());
    }
    // Never mix host pkg-config or Homebrew with a cross-target SDK.
    if env::var_os("HOST") != env::var_os("TARGET")
        || env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos")
    {
        return None;
    }
    let configured = Command::new(env::var_os("PKG_CONFIG").unwrap_or_else(|| "pkg-config".into()))
        .args([variable, "sdl3"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|path| PathBuf::from(path.trim()))
        .filter(|path| path.is_absolute());
    configured
        .into_iter()
        .chain(["/opt/homebrew", "/usr/local"].map(|prefix| PathBuf::from(prefix).join(directory)))
        .find(|path| files.iter().any(|file| path.join(file).is_file()))
}

fn main() {
    #[cfg(any(feature = "gpu", feature = "audio", feature = "window"))]
    {
        for key in ["PKG_CONFIG", "PKG_CONFIG_PATH", "PKG_CONFIG_LIBDIR"] {
            println!("cargo::rerun-if-env-changed={key}");
        }
        let mut bridge = cc::Build::new();
        if let Some(path) = sdl_dir(
            "SDL3_INCLUDE_DIR",
            "--variable=includedir",
            "include",
            &["SDL3/SDL.h"],
        ) {
            if cfg!(feature = "window")
                && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android")
            {
                println!(
                    "cargo::rerun-if-changed={}",
                    path.join("SDL3/SDL_version.h").display()
                );
            }
            bridge.include(path);
        }
        let mut source = |path| {
            println!("cargo::rerun-if-changed={path}");
            bridge.file(path);
        };
        source("src/sdl.c");
        #[cfg(feature = "gpu")]
        {
            source("src/native/bridge.c");
            source("src/native/graphics/bridge.c");
        }
        #[cfg(feature = "window")]
        {
            source("src/window/bridge.c");
            source("src/window/handles.c");
            if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
                println!("cargo::rustc-link-lib=android");
            }
            source("src/platform/bridge.c");
        }
        #[cfg(feature = "audio")]
        bridge.define("PIPIT_AUDIO", None);
        bridge.compile("pipit_sdl");
        if let Some(path) = sdl_dir(
            "SDL3_LIB_DIR",
            "--variable=libdir",
            "lib",
            &["libSDL3.dylib", "libSDL3.a"],
        ) {
            println!("cargo::rustc-link-search=native={}", path.display());
        }
        println!("cargo::rustc-link-lib=SDL3");
    }
}
