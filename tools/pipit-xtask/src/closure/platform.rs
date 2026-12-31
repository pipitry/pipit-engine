//! Audit each device selection in isolation, including build and test edges.
//! Resolving the workspace at once would also select the transitional hosts.
use super::*;

pub const CASES: &[(&str, &[&str])] = &[
    ("pipit-gpu", &["", "default", "all"]),
    ("pipit-wgpu", &["", "default", "all"]),
    ("pipit-pshd", &["", "default", "encode", "portable", "all"]),
    ("pipit-shaderc", &["", "default", "all"]),
    (
        "pipit-sdl",
        &[
            "",
            "default",
            "gpu",
            "audio",
            "window",
            "window,audio",
            "full",
            "all",
        ],
    ),
    ("pipit-window", &["", "default", "sdl", "default,sdl"]),
];

pub(super) fn check(
    root: &Path,
    denied: &[&str],
    normal: &[(&str, &str)],
    headless: &[(&str, &str)],
) -> Result<()> {
    native_matrix(
        root,
        denied,
        CASES.iter().chain(standalone::CASES),
        normal,
        headless,
        |name, flag, rows, _| validate(name, flag, "all", rows),
    )
}

// `None` means a different package or the explicitly selected legacy host.
fn subsystems(name: &str, flags: &str) -> Option<&'static str> {
    match name {
        "pipit-sdl" => Some(match flags {
            "gpu" => "gpu",
            "window" => "window",
            "window,audio" => "window audio",
            "audio" => "audio",
            "full" | "all" => "gpu audio window full",
            _ => "",
        }),
        "pipit-gpu" | "pipit-pshd" | "pipit-shaderc" => Some(""),
        "pipit-window" => match flags {
            "sdl" | "default,sdl" | "all" => Some("window"),
            _ => Some(""),
        },
        _ => None,
    }
}

pub(super) fn forbidden(name: &str, flags: &str, dep: &str, enabled: &str) -> Option<bool> {
    let has = |f: &str| enabled.split([',', ' ']).any(|x| x == f);
    let native = subsystems(name, flags)?;
    let allowed = match dep {
        "pipit-gpu" => match name {
            "pipit-gpu" => {
                standalone::exact(enabled, if flags.is_empty() { "" } else { "default" })
            }
            "pipit-window" | "pipit-sdl" => standalone::exact(enabled, ""),
            _ => false,
        },
        "pipit-pshd" => standalone::exact(
            enabled,
            match (name, flags) {
                ("pipit-shaderc", _) => "encode,portable",
                ("pipit-pshd", "all") => "default,encode,portable",
                ("pipit-pshd", _) => flags,
                _ => "",
            },
        ),
        "pipit-sdl" => {
            listed("pipit-sdl pipit-window", name)
                && standalone::exact(
                    enabled,
                    match (name, flags) {
                        ("pipit-sdl", "all") => "default,audio,full,gpu,window",
                        ("pipit-sdl", "default") => "default",
                        _ => native,
                    },
                )
        }
        graphics::RWH => listed(native, "window"),
        "cc" | "find-msvc-tools" | "shlex" => !native.is_empty(),
        "pipit-window" => dep == name && !has("bevy-compat") && !has("window-host"),
        _ => {
            name == "pipit-shaderc"
                && (dep == name
                    || listed(SERDE, dep)
                    || shader::restricted(dep)
                    || listed(
                        "serde_json itoa memchr zmij arrayvec autocfg bitflags bytemuck bytemuck_derive \
                     cfg-if equivalent foldhash hashbrown indexmap libm log num-traits once_cell \
                     thiserror thiserror-impl zerocopy zerocopy-derive",
                        dep,
                    ))
        }
    };
    Some(!allowed)
}

pub(super) fn required(name: &str, flags: &str, packages: &BTreeSet<&str>) -> Result<()> {
    if name == "pipit-wgpu" {
        ensure!(
            [
                graphics::RWH,
                "pipit-gpu",
                "pipit-pshd",
                "naga",
                "wgpu",
                "pollster"
            ]
            .iter()
            .all(|n| packages.contains(n)),
            "missing wgpu closure"
        );
    }
    if let Some(native) = subsystems(name, flags) {
        ensure!(
            packages.contains("pipit-pshd"),
            "{name}: missing shader format"
        );
        if name == shader::COMPILER {
            ensure!(
                shader::required(packages),
                "missing offline compiler dependencies"
            );
        }
        if matches!(name, "pipit-window" | "pipit-sdl") {
            ensure!(
                packages.contains("pipit-gpu"),
                "{name}: missing graphics contract"
            );
            ensure!(packages.contains("pipit-sdl"), "{name}: missing SDL model");
        }
        ensure!(
            packages.contains(graphics::RWH) == listed(native, "window"),
            "{name}: incorrect window handles"
        );
        if !native.is_empty() {
            ensure!(
                packages.contains("cc"),
                "{name}: missing native bridge builder"
            );
        }
    }
    Ok(())
}
