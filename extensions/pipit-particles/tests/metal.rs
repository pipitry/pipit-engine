//! Main-thread Metal test without adding build-time shader dependencies.
#![cfg(feature = "sdl")]
use std::{fs, io, path::Path, process::Command};

fn run(cmd: &mut Command) -> io::Result<()> {
    let status = cmd.env("SDL_AUDIO_DRIVER", "dummy").status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "{:?} failed: {status}",
            cmd.get_program()
        )));
    }
    Ok(())
}

#[test]
#[ignore = "requires Apple Metal, SDL3, Slang, SPIRV-Cross, DXC and dxv"]
fn ballistic_motion() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("target/ballistic-metal");
    fs::create_dir_all(&out)?;
    run(Command::new("forge").args(["build", "--locked", "-p", "pipit-shaderc"]))?;
    let compiler = root.join("target/debug/pipit-shaderc");
    for stage in ["vertex", "fragment"] {
        let entry = format!("ballistic_{stage}");
        let package = out.join(format!("{entry}.pshd"));
        run(Command::new(&compiler)
            .args(["compile", stage, &entry, "shaders/ballistic.slang"])
            .arg(&package)
            .args(["--msl", "--dxil"]))?;
        run(Command::new(&compiler).arg("check").arg(&package))?;
    }
    fs::write(
        out.join("Cargo.toml"),
        r#"
[workspace]
[package]
name = "ballistic-metal"
version = "0.0.0"
edition = "2024"
publish = false
[[bin]]
name = "ballistic-metal"
path = "../../extensions/pipit-particles/tests/metal/host.rs"
[dependencies]
pipit-gpu = { path = "../../crates/pipit-gpu" }
pipit-particles = { path = "../../extensions/pipit-particles", features = ["sdl"] }
pipit-sdl = { path = "../../crates/pipit-sdl", features = ["gpu"] }
image = { version = "0.25", default-features = false, features = ["png"] }
"#,
    )?;
    fs::copy(root.join("Cargo.lock"), out.join("Cargo.lock"))?;
    run(Command::new("forge")
        .current_dir(&out)
        .args(["run", "--offline"]))
}
