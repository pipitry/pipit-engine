//! Opt-in main-thread GPU conformance. The compiler is a binary-only tool,
//! not a linkable Rust library. Nothing here runs in a package build script.
#![cfg(feature = "sdl")]
use std::{fs, path::Path, process::Command};

// The host (not pipit-ui) loads PSHD: pipit-sdl borrows Shader and Layout
// through StageSpec but doesn't re-export their constructors. Exercise that
// real downstream contract without adding a package to the root workspace.
const HOST: &str = r#"
[workspace]
[package]
name = "ui-metal"
version = "0.0.0"
edition = "2024"
publish = false
[[bin]]
name = "ui-metal"
path = "../../extensions/pipit-ui/tests/metal/host.rs"
[dependencies]
pipit-gpu = { path = "../../crates/pipit-gpu" }
pipit-ui = { path = "../../extensions/pipit-ui", features = ["sdl", "ttf"] }
pipit-sdl = { path = "../../crates/pipit-sdl", features = ["gpu"] }
pipit-pshd = { path = "../../crates/pipit-pshd" }
"#;

fn run(cmd: &mut Command) {
    let status = cmd
        .env_remove("CARGO_TARGET_DIR")
        .env("SDL_AUDIO_DRIVER", "dummy")
        .env("PIPIT_REQUIRE_SYSTEM_FONT", "1")
        .status()
        .expect("start conformance step");
    assert!(status.success(), "{:?}: {status}", cmd.get_program());
}

#[test]
#[ignore = "requires Apple Metal, SDL3, SDL3_ttf, Slang, SPIRV-Cross, DXC and dxv"]
fn downstream_metal() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace");
    let out = root.join("target/ui-metal");
    fs::create_dir_all(&out).expect("output directory");
    let compiler = root.join("target/debug/pipit-shaderc");
    run(Command::new("forge").current_dir(&root).args([
        "build",
        "--locked",
        "-p",
        "pipit-shaderc",
    ]));
    for name in ["ui", "patch"] {
        for (stage, suffix) in [("vertex", "Vertex"), ("fragment", "Fragment")] {
            let entry = format!("{name}{suffix}");
            let package = out.join(format!("{entry}.pshd"));
            run(Command::new(&compiler)
                .args(["compile", stage, &entry])
                .arg(format!("shaders/{name}.slang"))
                .arg(&package)
                .args(["--msl", "--dxil"]));
            run(Command::new(&compiler).arg("check").arg(&package));
        }
    }
    fs::write(out.join("Cargo.toml"), HOST).expect("host manifest");
    fs::copy(root.join("Cargo.lock"), out.join("Cargo.lock")).expect("seed dependency versions");
    run(Command::new("forge").current_dir(&out).args([
        "clippy",
        "--offline",
        "--release",
        "--",
        "-D",
        "warnings",
    ]));
    run(Command::new("forge")
        .current_dir(&out)
        .args(["build", "--offline", "--release"]));
    let probe = out.join("target/release/ui-metal");
    run(Command::new(&probe).env_remove("MTL_DEBUG_LAYER").arg(&out));
    run(Command::new(&probe).env("MTL_DEBUG_LAYER", "1").arg(&out));
}
