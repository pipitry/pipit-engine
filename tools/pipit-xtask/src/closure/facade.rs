//! Check Cargo's resolved umbrella, including weak forwarding and feature unions.
use super::*;
use standalone::exact;

const CASES: &[&str] = &[
    "",
    "default",
    "gpu",
    "gpu,ui,particles",
    "wgpu",
    "wgpu,ui,particles",
    "wgpu-native",
    "wgpu-native,window,audio,ui,particles",
    "native",
    "native,wgpu",
    "full-core,wgpu-native",
    "full-core,native,wgpu",
    "ecs",
    "window",
    "playback",
    "full-core",
    "full-core,native",
    "ui",
    "audio",
    "physics",
    "particles",
    "save",
    "addressables",
    "mod",
    "quickjs",
    "ui-sdl",
    "particles-sdl",
    "audio-sdl",
    "full-extensions",
    "full-extensions,native",
    "full-core,full-extensions",
    "all",
];

pub(super) fn check(root: &Path, denied: &[&str]) -> Result<()> {
    parallel_each(CASES, |flags| {
        for dev in [false, true] {
            let rows = resolved(root, "pipit-engine", flags, "all", dev)?;
            reject_tokens(&rows, denied)?;
            validate(flags, &rows).with_context(|| format!("facade [{flags}] dev={dev}"))?;
        }
        Ok(())
    })
}
fn validate(flags: &str, rows: &str) -> Result<()> {
    let selected = |gate: &str| wants(flags, gate);
    let core = selected("full-core");
    let ext = selected("full-extensions");
    let native = selected("native");
    let surface = selected("wgpu-native");
    let alternate = surface || selected("wgpu");
    let gpu = alternate || native || selected("gpu");
    let mut expected = BTreeSet::from([
        "pipit-engine",
        "pipit-core",
        "pipit-headless",
        "pipit-ecs",
        "pipit-sdl",
        "pipit-pshd",
        "pipit-gpu",
        "pipit-2d",
    ]);
    if native || alternate {
        expected.insert(graphics::RWH);
    }
    if alternate {
        expected.extend(["pipit-wgpu", "naga", "wgpu", "pollster"]);
    }
    for name in ["pipit-window", "pipit-flow", "pipit-playback", "pipit-full"] {
        if core || selected(&name[6..]) {
            expected.insert(name);
        }
    }
    for name in arch::publish::EXTENSIONS {
        let gate = &name[6..];
        if ext || selected(gate) || selected(&format!("{gate}-sdl")) {
            expected.insert(name);
        }
    }
    if expected.contains("pipit-ui") {
        expected.extend(["pipit-ui-macros", "pipit-css"]);
    }
    if expected.contains("pipit-mod") {
        expected.insert("pipit-quickjs");
    }
    let packages = audit_selection("pipit-engine", "all", rows, alternate, |dep, enabled| {
        if dep == graphics::RWH {
            return !(native || alternate);
        }
        if !dep.starts_with("pipit-") {
            return listed("quickjs-oxide basis-universal rusqlite", dep);
        }
        if !expected.contains(dep) {
            return true;
        }
        let features = match dep {
            "pipit-engine" => {
                return [
                    ("gpu", gpu),
                    ("native", native),
                    ("wgpu", alternate),
                    ("wgpu-native", surface),
                ]
                .iter()
                .any(|(flag, needed)| enabled.split([',', ' ']).any(|f| f == *flag) != *needed);
            }
            "pipit-sdl" if native => "audio,full,gpu,window",
            "pipit-sdl" if surface => "audio,window",
            "pipit-sdl" if selected("audio-sdl") => "audio",
            "pipit-sdl" if selected("ui-sdl") || selected("particles-sdl") => "gpu",
            "pipit-pshd" if alternate => "portable",
            "pipit-full" => {
                return !exact(
                    enabled,
                    &[
                        ("gpu", gpu),
                        ("wgpu", alternate),
                        ("wgpu-native", surface),
                        ("native", native),
                        ("sdl", native),
                    ]
                    .into_iter()
                    .filter_map(|(f, on)| on.then_some(f))
                    .collect::<Vec<_>>()
                    .join(","),
                );
            }
            "pipit-window" | "pipit-audio"
                if native || surface || dep == "pipit-audio" && selected("audio-sdl") =>
            {
                "sdl"
            }
            "pipit-2d" | "pipit-ui" | "pipit-particles"
                if native || selected(&format!("{}-sdl", &dep[6..])) =>
            {
                "gpu,sdl"
            }
            "pipit-2d" | "pipit-ui" | "pipit-particles" if gpu => "gpu",
            _ => "",
        };
        !exact(enabled, features)
    })?;
    ensure!(
        expected.is_subset(&packages),
        "missing packages: {:?}",
        expected.difference(&packages)
    );
    Ok(())
}

#[test]
fn backend_authority_requires_its_own_root_selection() {
    for flags in ["gpu,ui,particles", "wgpu-native,window,audio,ui,particles"] {
        let rows = tree(Path::new("../.."), "pipit-engine", flags, "all").unwrap();
        validate(flags, &rows).unwrap();
        for extra in [
            "pipit-sdl v0|audio,window,gpu",
            "pipit-pshd v0|portable,encode",
            "pipit-ui v0|gpu,sdl",
            "wgpu v31.0.1|gles",
            "naga v31.0.1|wgsl-out",
            &format!("pipit-wgpu v{}|default", graphics::WORKSPACE),
        ] {
            assert!(
                validate(flags, &format!("{rows}\n{extra}")).is_err(),
                "{flags} {extra}"
            );
        }
    }
}

#[test]
fn single_extension_does_not_activate_its_peers_or_devices() {
    let rows = "pipit-engine v0|mod\npipit-core v0|\npipit-headless v0|\npipit-ecs v0|\npipit-sdl v0|\npipit-pshd v0|\npipit-gpu v0|\npipit-2d v0|\npipit-mod v0|\npipit-quickjs v0|";
    validate("mod", rows).unwrap();
    for extra in [
        "pipit-audio v0|",
        "pipit-quickjs v0|runtime",
        "pipit-sdl v0|gpu",
    ] {
        assert!(validate("mod", &format!("{rows}\n{extra}")).is_err());
    }
}
