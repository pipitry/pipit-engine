//! Isolated native selections. No device headers, libraries or linker are needed.
use super::*;
use engine::standalone::exact;

pub const CASES: &[(&str, &[&str])] = &[
    (
        "pipit-ui",
        &[
            "",
            "default",
            "gpu",
            "gpu,ttf",
            "gpu,hot-reload",
            "hot-reload",
            "ttf",
            "default,ttf",
            "ttf,hot-reload",
            "sdl",
            "default,sdl",
            "sdl,hot-reload",
            "ttf,sdl",
            "ttf,sdl,hot-reload",
            "all",
        ],
    ),
    (
        "pipit-audio",
        &[
            "",
            "default",
            "sdl",
            "default,sdl",
            "vorbis",
            "default,vorbis",
            "sdl,vorbis",
        ],
    ),
    (
        "pipit-addressables",
        &[
            "",
            "default",
            "build",
            "native-runtime",
            "build,native-runtime",
            "pack",
            "build,pack",
            "native-runtime,pack",
        ],
    ),
    (
        "pipit-particles",
        &["", "gpu", "default", "sdl", "default,sdl"],
    ),
];

const UI: &str = "pipit-css pipit-ui-macros arrayvec serde_json itoa memchr zmij slotmap smallvec taffy version_check";
const POD: &str = "bytemuck bytemuck_derive proc-macro2 quote syn unicode-ident";
const BUILD: &str = "cc find-msvc-tools shlex";

pub(super) fn forbidden(name: &str, flags: &str, dep: &str, enabled: &str) -> Option<bool> {
    let has = |flag: &str| enabled.split([',', ' ']).any(|s| s == flag);
    let vorbis = wants(flags, "vorbis");
    let ttf = wants(flags, "ttf");
    let sdl = wants(flags, "sdl");
    let gpu = sdl || wants(flags, "gpu");
    let allowed = match name {
        "pipit-ui" => match dep {
            "pipit-ui" => {
                has("gpu") == gpu
                    && has("ttf") == ttf
                    && has("sdl") == sdl
                    && has("hot-reload") == wants(flags, "hot-reload")
            }
            // Cargo appends (*) for repeated packages, not a feature.
            "pipit-sdl" => sdl && matches!(enabled, "gpu" | "gpu (*)"),
            "pipit-gpu" | "pipit-pshd" => gpu && exact(enabled, ""),
            _ => {
                listed(UI, dep)
                    || listed(POD, dep)
                    || listed(SERDE, dep)
                    || (ttf || sdl) && listed(BUILD, dep)
            }
        },
        "pipit-audio" => match dep {
            "pipit-audio" => exact(enabled, flags),
            "pipit-gpu" | "pipit-pshd" => exact(enabled, ""),
            "pipit-sdl" => exact(enabled, if sdl { "audio" } else { "" }),
            "lewton" => vorbis && exact(enabled, "default,ogg"),
            "ogg" => vorbis && exact(enabled, ""),
            "byteorder" | "tinyvec" => vorbis,
            _ => sdl && listed(BUILD, dep),
        },
        "pipit-addressables" => {
            let basis = wants(flags, "build");
            let build = basis || wants(flags, "pack");
            let image = build || wants(flags, "native-runtime");
            match dep {
                "pipit-addressables" => exact(enabled, flags),
                "basis-universal" | "basis-universal-sys" => basis && exact(enabled, ""),
                "blake3" => build && exact(enabled, "default,std"),
                "image" => image && exact(enabled, "jpeg,png"),
                "zstd" => exact(enabled, ""),
                "zstd-safe" | "zstd-sys" => exact(enabled, "std"),
                "bitflags" => basis || image,
                _ => {
                    listed(JSON, dep)
                        || listed(SERDE, dep)
                        || listed(BUILD, dep)
                        || listed(PACK, dep)
                        || basis && dep == "lazy_static"
                        || build && listed("arrayvec constant_time_eq cpufeatures", dep)
                        || image && (listed(PNG, dep) || listed("zune-core zune-jpeg", dep))
                }
            }
        }
        "pipit-particles" => match dep {
            "pipit-sdl" => sdl && exact(enabled, "gpu"),
            "pipit-gpu" | "pipit-pshd" => gpu && exact(enabled, ""),
            "image" => exact(enabled, "png"),
            _ if dep == name => exact(
                enabled,
                &format!("{flags},{}", if sdl { "gpu" } else { "" }),
            ),
            _ => {
                listed(POD, dep)
                    || listed(JSON, dep)
                    || listed(SERDE, dep)
                    || sdl && listed(BUILD, dep)
                    || listed(PNG, dep)
                    || dep == "bitflags"
            }
        },
        _ => return None,
    };
    Some(!allowed)
}

const JSON: &str = "serde_json itoa memchr zmij";
const PACK: &str = "cfg-if crc32fast getrandom jobserver libc lz4_flex pkg-config quick-xml r-efi";
const PNG: &str = "adler2 autocfg bytemuck byteorder-lite cfg-if crc32fast fdeflate flate2
    miniz_oxide moxcms num-traits png pxfm simd-adler32";

pub(super) fn required(name: &str, flags: &str, packages: &BTreeSet<&str>) -> Result<()> {
    let ttf = wants(flags, "ttf");
    let mut required = vec![];
    if wants(flags, "gpu") && listed("pipit-ui pipit-particles", name) {
        required.push("pipit-gpu pipit-pshd");
    }
    match name {
        "pipit-ui" => {
            required.push("pipit-css pipit-ui-macros");
            if wants(flags, "sdl") {
                required.push("pipit-sdl pipit-gpu pipit-pshd");
            }
        }
        "pipit-audio" => required.push("pipit-sdl pipit-gpu pipit-pshd"),
        "pipit-particles" => {
            if wants(flags, "sdl") {
                required.push("pipit-sdl pipit-gpu pipit-pshd");
            }
        }
        "pipit-addressables" => {
            if wants(flags, "build") {
                required.push("basis-universal basis-universal-sys cc");
            }
            if wants(flags, "build") || wants(flags, "pack") || wants(flags, "native-runtime") {
                required.push("image");
            }
            if wants(flags, "build") || wants(flags, "pack") {
                required.push("blake3");
            }
        }
        _ => return Ok(()),
    }
    if name == "pipit-audio" && wants(flags, "vorbis") {
        required.push("lewton ogg byteorder tinyvec");
    }
    if ttf || wants(flags, "sdl") {
        required.push("cc");
    }
    for dep in required.into_iter().flat_map(str::split_ascii_whitespace) {
        ensure!(packages.contains(dep), "{name}: missing {dep}");
    }
    Ok(())
}
