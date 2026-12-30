//! SDL video must initialize on the process main thread, not a libtest worker.
#![cfg(feature = "sdl")]
use std::{fs, path::Path, process::Command};

#[test]
#[ignore = "requires Apple Metal, SDL3 and offline shader tools"]
fn target_sampler() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("target/sampler-metal");
    fs::create_dir_all(&out).unwrap();
    let run = |cmd: &mut Command| {
        assert!(
            cmd.env("SDL_AUDIO_DRIVER", "dummy")
                .status()
                .unwrap()
                .success()
        );
    };
    run(Command::new("forge").args(["build", "--locked", "-p", "pipit-shaderc"]));
    let compile = |stage: &str, entry: &str, source: &str| {
        run(Command::new(root.join("target/debug/pipit-shaderc"))
            .args(["compile", stage, entry])
            .arg(format!("{source}.slang"))
            .arg(out.join(format!("{entry}.pshd")))
            .arg("--msl"));
    };
    for (stage, entry, source) in [
        ("vertex", "quad_vertex", "vertex"),
        ("fragment", "quad_fragment", "quad"),
        ("vertex", "fullscreen", "present"),
        ("fragment", "storeEncoded", "present"),
        ("fragment", "present", "present"),
    ] {
        compile(stage, entry, &format!("shaders/{source}"));
    }
    for kernel in ["initialize", "increment", "copyValue"] {
        compile("compute", kernel, "tests/metal/order");
    }
    fs::write(
        out.join("Cargo.toml"),
        r#"
[workspace]
[package]
name = "sampler-metal"
version = "0.0.0"
edition = "2024"
publish = false
[[bin]]
name = "sampler-metal"
path = "../../crates/pipit-2d/tests/metal/host.rs"
[dependencies]
image = { version = "0.25", default-features = false, features = ["png"] }
pipit-2d = { path = "../../crates/pipit-2d", features = ["sdl"] }
pipit-sdl = { path = "../../crates/pipit-sdl", features = ["gpu"] }
"#,
    )
    .unwrap();
    fs::copy(root.join("Cargo.lock"), out.join("Cargo.lock")).unwrap();
    run(Command::new("forge")
        .current_dir(&out)
        .args(["run", "--offline"]));
}
