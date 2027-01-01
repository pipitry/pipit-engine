//! SDL video must be initialized on the process main thread, not a test worker.
#![cfg(feature = "gpu")]

#[test]
#[ignore = "requires a GPU and the offline executors packages in PIPIT_SHADER_DIR"]
fn near_far_and_hidden_instances_are_clipped_not_clamped() -> std::io::Result<()> {
    let shaders = std::env::var_os("PIPIT_SHADER_DIR").ok_or(std::io::ErrorKind::NotFound)?;
    let status = std::process::Command::new(env!("CARGO"))
        .env_remove("CARGO_TARGET_DIR")
        .env("SDL_AUDIO_DRIVER", "dummy")
        .args([
            "run",
            "--locked",
            "--features",
            "gpu",
            "--example",
            "executors",
            "--",
        ])
        .arg(shaders)
        .status()?;
    assert!(status.success());
    Ok(())
}
