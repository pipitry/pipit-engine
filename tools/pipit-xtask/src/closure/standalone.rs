//! Isolated native selections. No device headers, libraries or linker are needed.
use super::*;

pub const CASES: &[(&str, &[&str])] = &[
    ("pipit-engine", &["", "default", "native", "default,native"]),
    (
        "pipit-full",
        &[
            "",
            "default",
            "sdl",
            "native",
            "default,native",
            "gpu",
            "wgpu",
            "wgpu-native",
            "native,wgpu",
            "all",
        ],
    ),
    ("pipit-2d", &["", "default", "gpu", "sdl", "default,sdl"]),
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
    let surface = wants(flags, "wgpu-native");
    let alt = surface || wants(flags, "wgpu");
    let allowed = match name {
        "pipit-full" => match dep {
            "pipit-sdl" if surface && !sdl => exact(enabled, "window,audio"),
            "pipit-pshd" if alt => exact(enabled, "portable"),
            "pipit-wgpu" if alt => exact(enabled, ""),
            _ if alt && !dep.starts_with("pipit-") => {
                graphics::in_backend(dep, enabled) || (sdl || surface) && listed(BUILD, dep)
            }
            "pipit-sdl" => exact(enabled, if sdl { "audio,full,gpu,window" } else { "" }),
            "pipit-gpu" | "pipit-pshd" => exact(enabled, ""),
            _ => dep == name || listed(BASE, dep) || sdl && listed(BUILD, dep),
        },
        "pipit-engine" => match dep {
            "pipit-flow" => wants(flags, "flow"),
            _ if wants(flags, "flow") && listed(SERDE, dep) => true,
            "pipit-sdl" => exact(enabled, if sdl { "audio,full,gpu,window" } else { "" }),
            "pipit-gpu" | "pipit-pshd" => exact(enabled, ""),
            "pipit-2d" => exact(enabled, if sdl { "gpu,sdl" } else { "" }),
            "pipit-engine" => !has("bevy-compat") && has("gpu") == sdl && !has("headless"),
            _ => listed(BASE, dep) || listed(POD, dep) || sdl && listed(BUILD, dep),
        },
        "pipit-2d" => match dep {
            "pipit-2d" => exact(
                enabled,
                &format!("{flags},{}", if sdl { "gpu" } else { "" }),
            ),
            "pipit-sdl" => sdl && exact(enabled, "gpu,window"),
            "pipit-gpu" | "pipit-pshd" => (sdl || wants(flags, "gpu")) && exact(enabled, ""),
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
        "pipit-2d" if wants(flags, "gpu") => required.push("pipit-gpu pipit-pshd"),
        "pipit-full" => {
            required.push(BASE);
            if wants(flags, "wgpu") || wants(flags, "wgpu-native") {
                required.push("pipit-wgpu raw-window-handle wgpu naga pollster");
            }
        }
        "pipit-engine" => required.extend([BASE, "pipit-2d"]),
        _ => return Ok(()),
    }
    if sdl || wants(flags, "wgpu-native") {
        required.push("cc raw-window-handle");
    }
    for dep in required.into_iter().flat_map(str::split_ascii_whitespace) {
        ensure!(packages.contains(dep), "{name}: missing {dep}");
    }
    Ok(())
}
