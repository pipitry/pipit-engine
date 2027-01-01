//! Independent forbidden sets. Always accept the minimal positive tree first,
//! so a missing required edge cannot make a negative test pass accidentally.
use super::*;
const GPU: &str = "bevy_render bevy_sprite_render bevy_ui_render wgpu";
const CLIENT: &str = "bevy_window winit bevy_audio cpal alsa alsa-sys";
const VM: &str = "mlua mlua-sys mlua_derive lua-src luajit-src luau0-src luau-sys rlua";
fn reject_additions(name: &str, flags: &str, target: &str, base: &str, groups: &[&str]) {
    let control = validate(name, flags, target, base);
    assert!(control.is_ok(), "{name} [{flags}] {target}: {control:?}");
    for dep in groups
        .iter()
        .chain([&VM])
        .flat_map(|s| s.split_whitespace())
        .filter(|d| *d != name)
    {
        let row = format!("{dep} v0|default (*)");
        let tree = format!("{base}\n{row}");
        let result = validate(name, flags, target, &tree);
        assert!(result.is_err(), "{name} [{flags}] accepted {row}");
        let error = result.unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("unexpected {row}"),
            "{name} [{flags}] {target} -> {dep}"
        );
    }
}
#[test]
fn playback_cannot_hide_winit_behind_helper() {
    validate("pipit-playback", "", "", "pipit-playback v0|\nhelper v0|").unwrap();
    assert!(
        validate(
            "pipit-playback",
            "",
            "",
            "pipit-playback v0|\nhelper v0|\nwinit v0|"
        )
        .is_err()
    );
}
#[test]
fn resolution_arguments() {
    for (flags, expected) in [
        ("default", vec![]),
        ("default,gpu", vec!["--features", "gpu"]),
        ("gpu", vec!["--no-default-features", "--features", "gpu"]),
        ("all", vec!["--all-features"]),
    ] {
        let mut cmd = Command::new("cargo");
        selection(&mut cmd, flags);
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), expected);
    }
}

#[test]
fn tree_ignores_forced_color() -> Result<()> {
    // Force CI's environment without changing it for parallel tests.
    if std::env::var("CARGO_TERM_COLOR").as_deref() != Ok("always") {
        let result = output(
            Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "closure::matrix_tests::tree_ignores_forced_color",
                ])
                .env("CARGO_TERM_COLOR", "always"),
        )?;
        assert!(result.contains("1 passed"), "{result}");
        return Ok(());
    }

    // The native facade reaches pipit-sdl both directly and through pipit-2d.
    let rows = tree(Path::new("../.."), "pipit-engine", "native", "all")?;
    validate("pipit-engine", "native", "all", &rows)?;
    assert!(rows.contains(" (*)"));
    assert!(!rows.contains('\x1b'));
    Ok(())
}

#[test]
fn platform_resolves_without_building_native_dependencies() {
    // Also run against the actual standalone manifests in the feature matrix.
    platform::check(Path::new("../.."), &[], &[], &[]).unwrap();
}

#[test]
fn platform_models_and_bridges_have_exact_closures() {
    let mut cases: BTreeSet<_> = platform::CASES
        .iter()
        .flat_map(|&(name, flags)| flags.iter().map(move |&f| (name, f)))
        .collect();
    for (name, flags) in [
        ("pipit-gpu", "default all"),
        ("pipit-wgpu", "default all"),
        ("pipit-pshd", "default encode portable all"),
        ("pipit-shaderc", "default all"),
        (
            "pipit-sdl",
            "default gpu audio window window,audio full all",
        ),
        ("pipit-window", "default sdl default,sdl"),
    ] {
        for flag in std::iter::once("").chain(flags.split_whitespace()) {
            assert!(cases.remove(&(name, flag)), "{name} [{flag}]");
            let subsystem = match (name, flag) {
                ("pipit-window", "sdl" | "default,sdl") => "window",
                ("pipit-sdl", "all" | "full") => "audio,window,full,gpu",
                ("pipit-sdl", "gpu" | "audio" | "window" | "window,audio") => flag,
                _ => "",
            };
            let shader = match (name, flag) {
                ("pipit-pshd", "all") => "encode,default,portable",
                ("pipit-pshd", _) => flag,
                _ => "",
            };
            let mut good = format!("pipit-pshd v0|{shader}");
            if matches!(name, "pipit-shaderc" | "pipit-wgpu") {
                good = tree(Path::new("../.."), name, flag, "all").unwrap();
            } else if name == "pipit-gpu" {
                good += if flag.is_empty() {
                    "\npipit-gpu v0|"
                } else {
                    "\npipit-gpu v0|default"
                };
            } else if name != "pipit-pshd" {
                let device = match (name, flag) {
                    ("pipit-sdl", "default") => "default",
                    ("pipit-sdl", "all") => "audio,default,window,full,gpu",
                    _ => subsystem,
                };
                good += &format!("\npipit-sdl v0|{device}\npipit-gpu v0|");
                if name != "pipit-sdl" {
                    good += &format!("\n{name} v0|{flag}");
                }
            }
            let mut bad = vec![
                GPU,
                CLIENT,
                "bevy_ecs bevy_app bevy_reflect wgpu-types rodio sdl3-sys alien-host",
            ];
            if name == "pipit-gpu" {
                bad.push("pipit-sdl pipit-window pipit-shaderc helper");
            }
            if wants(subsystem, "window") {
                good += "\nraw-window-handle v0.6.2|";
            }
            if subsystem.is_empty() {
                bad.push("cc find-msvc-tools shlex");
            } else {
                good += "\ncc v1|\nfind-msvc-tools v0|\nshlex v2|default,std";
            }
            reject_additions(name, flag, "all", &good, &bad);
        }
    }
    assert!(cases.is_empty());
}

#[test]
fn handles_follow_window_not_audio_or_gpu() {
    for flags in ["", "gpu", "audio", "window", "window,audio"] {
        let rows = tree(Path::new("../.."), "pipit-sdl", flags, "all").unwrap();
        let check = |s: &str| validate("pipit-sdl", flags, "all", s);
        check(&rows).unwrap();
        if wants(flags, "window") {
            assert!(check(&rows.replace("raw-window-handle", "other")).is_err());
        } else {
            assert!(check(&format!("{rows}\nraw-window-handle v0.6.2|")).is_err());
        }
        if flags != "gpu" {
            assert!(check(&format!("{rows}\npipit-sdl v0|{flags},gpu")).is_err());
        }
    }
}

#[test]
fn wrong_subsystem_or_runtime_encoder_is_rejected_at_its_row() {
    let base = "pipit-window v0|sdl\npipit-sdl v0|window\nraw-window-handle v0.6.2|\npipit-pshd v0|\npipit-gpu v0|\ncc v1|";
    let check = |tree: &str| validate("pipit-window", "sdl", "all", tree);
    assert!(check(base).is_ok());
    for row in [
        "pipit-sdl v0|audio",
        "pipit-sdl v0|window,gpu",
        "pipit-sdl v0|window,unexpected",
        "pipit-gpu v0|default",
        "pipit-pshd v0|default",
        "pipit-pshd v0|encode",
        "pipit-pshd v0|portable",
    ] {
        let error = check(&format!("{base}\n{row}")).unwrap_err();
        assert_eq!(error.to_string(), format!("unexpected {row}"));
    }
}

#[test]
fn core_only_selections() {
    for (name, flags) in [("pipit-playback", ""), ("pipit-flow", "")] {
        let base = format!("{name} v0|{flags}");
        reject_additions(name, flags, "", &base, &["pipit-foreign rodio"]);
    }
    for &(name, flags) in standalone::CASES {
        for flag in flags {
            let rows = tree(Path::new("../.."), name, flag, "all").unwrap();
            reject_additions(
                name,
                flag,
                "all",
                &rows,
                &["bevy_ecs wgpu naga winit cpal rodio sdl3-sys pipit-foreign unknown-helper"],
            );
        }
    }
}

#[test]
fn scene_rejects_feature_drift_on_each_row() {
    for flags in ["sdl", "default,sdl"] {
        let tree = tree(Path::new("../.."), "pipit-2d", flags, "all").unwrap();
        let check = |data: &str| validate("pipit-2d", flags, "all", data);
        check(&tree).unwrap();
        for row in [
            "pipit-2d v0|",
            "pipit-sdl v0|window",
            "pipit-sdl v0|gpu,window,unexpected-device-feature",
            "pipit-pshd v0|unknown",
        ] {
            assert!(check(&format!("{tree}\n{row}")).is_err(), "{row}");
        }
    }
}
