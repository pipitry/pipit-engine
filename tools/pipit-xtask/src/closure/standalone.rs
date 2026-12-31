//! Isolated native selections. No device headers, libraries or linker are needed.
use super::*;

pub const CASES: &[(&str, &[&str])] = &[
    ("pipit-engine", &["", "default", "native", "default,native"]),
    (
        "pipit-full",
        &["", "default", "sdl", "native", "default,native", "all"],
    ),
    ("pipit-2d", &["", "default", "sdl", "default,sdl"]),
];

const BASE: &str = "pipit-core pipit-headless pipit-ecs pipit-sdl pipit-gpu pipit-pshd";
const POD: &str = "bytemuck bytemuck_derive proc-macro2 quote syn unicode-ident";
const BUILD: &str = "cc find-msvc-tools shlex raw-window-handle";

fn devices(flags: &str) -> bool {
    wants(flags, "native") || wants(flags, "sdl")
}

/// Compare the feature column of `tree --format {p}|{f}` as a set. Cargo
/// decorates repeated nodes with `(*)`; that is not a feature.
pub fn exact(enabled: &str, expected: &str) -> bool {
    fn tokens(s: &str) -> BTreeSet<&str> {
        s.strip_suffix(" (*)")
            .unwrap_or(s)
            .split([',', ' '])
            .filter(|f| !f.is_empty())
            .collect()
    }
    tokens(enabled) == tokens(expected)
}

pub(super) fn forbidden(name: &str, flags: &str, dep: &str, enabled: &str) -> Option<bool> {
    let has = |flag: &str| enabled.split([',', ' ']).any(|s| s == flag);
    let sdl = devices(flags);
    let allowed = match name {
        "pipit-full" => match dep {
            "pipit-sdl" => exact(enabled, if sdl { "audio,full,gpu,window" } else { "" }),
            "pipit-gpu" | "pipit-pshd" => exact(enabled, ""),
            _ => dep == name || listed(BASE, dep) || sdl && listed(BUILD, dep),
        },
        "pipit-engine" => match dep {
            "pipit-flow" => wants(flags, "flow"),
            _ if wants(flags, "flow") && listed(SERDE, dep) => true,
            "pipit-sdl" => exact(enabled, if sdl { "audio,full,gpu,window" } else { "" }),
            "pipit-gpu" | "pipit-pshd" => exact(enabled, ""),
            "pipit-2d" => exact(enabled, if sdl { "sdl" } else { "" }),
            "pipit-engine" => !has("bevy-compat") && !has("gpu") && !has("headless"),
            _ => listed(BASE, dep) || listed(POD, dep) || sdl && listed(BUILD, dep),
        },
        "pipit-2d" if matches!(flags, "" | "default" | "sdl" | "default,sdl") => match dep {
            "pipit-2d" => exact(enabled, flags),
            "pipit-sdl" => sdl && exact(enabled, "gpu,window"),
            "pipit-gpu" | "pipit-pshd" => sdl && exact(enabled, ""),
            _ => listed(POD, dep) || sdl && listed(BUILD, dep),
        },
        _ => return None,
    };
    Some(!allowed)
}

pub(super) fn required(name: &str, flags: &str, packages: &BTreeSet<&str>) -> Result<()> {
    let sdl = devices(flags);
    let mut required = vec![];
    match name {
        "pipit-2d" if sdl => required.push("pipit-sdl pipit-gpu pipit-pshd"),
        "pipit-full" => required.push(BASE),
        "pipit-engine" => required.extend([BASE, "pipit-2d"]),
        _ => return Ok(()),
    }
    if sdl {
        required.push("cc raw-window-handle");
    }
    for dep in required.into_iter().flat_map(str::split_ascii_whitespace) {
        ensure!(packages.contains(dep), "{name}: missing {dep}");
    }
    Ok(())
}
