fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "ttf")]
    native();
}

#[cfg(feature = "ttf")]
fn native() {
    use std::{env, path::PathBuf};

    println!("cargo:rerun-if-changed=src/text/bridge.c");
    let mut cc = cc::Build::new();
    for (variable, package, header) in [
        ("SDL3_TTF_DIR", "sdl3_ttf", "SDL3_ttf/SDL_ttf.h"),
        ("SDL3_DIR", "sdl3", "SDL3/SDL.h"),
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
        let prefix = env::var_os(variable).map(PathBuf::from).or_else(|| {
            if env::var_os("HOST") != env::var_os("TARGET") {
                return None;
            }
            ["/opt/homebrew", "/usr/local", "/usr"]
                .into_iter()
                .map(PathBuf::from)
                .flat_map(|p| [p.join("opt").join(package), p])
                .find(|p| p.join("include").join(header).is_file())
        });
        if let Some(dir) = prefix {
            let include = dir.join("include");
            let path = include.join(header);
            assert!(path.is_file(), "{variable}: missing {}", path.display());
            println!("cargo:rerun-if-changed={}", path.display());
            cc.include(include);
            println!(
                "cargo:rustc-link-search=native={}",
                dir.join("lib").display()
            );
        }
    }
    cc.file("src/text/bridge.c").compile("pipit_text_bridge");
    println!("cargo:rustc-link-lib=SDL3_ttf");
    println!("cargo:rustc-link-lib=SDL3");
}
