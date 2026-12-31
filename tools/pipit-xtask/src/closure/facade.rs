//! Check Cargo's resolved umbrella, including weak forwarding and feature unions.
use super::*;
use standalone::exact;

const CASES: &[&str] = &[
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
        let rows = tree(root, "pipit-engine", flags, "all")?;
        reject_tokens(&rows, denied)?;
        validate(flags, &rows).with_context(|| format!("facade [{flags}]"))
    })
}
fn validate(flags: &str, rows: &str) -> Result<()> {
    let selected = |gate: &str| wants(flags, gate);
    let core = selected("full-core");
    let ext = selected("full-extensions");
    let native = selected("native");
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
    if native {
        expected.insert(graphics::RWH);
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
    let packages = audit("pipit-engine", "all", rows, |dep, enabled| {
        if dep == graphics::RWH {
            return !native;
        }
        if !dep.starts_with("pipit-") {
            return listed("quickjs-oxide basis-universal rusqlite", dep);
        }
        if !expected.contains(dep) {
            return true;
        }
        let features = match dep {
            "pipit-engine" => return false,
            "pipit-sdl" if native => "audio,full,gpu,window",
            "pipit-sdl" if selected("audio-sdl") => "audio",
            "pipit-sdl" if selected("ui-sdl") || selected("particles-sdl") => "gpu",
            "pipit-full" if native => "native,sdl",
            "pipit-2d" | "pipit-window" if native => "sdl",
            "pipit-ui" | "pipit-particles" | "pipit-audio"
                if native || selected(&format!("{}-sdl", &dep[6..])) =>
            {
                "sdl"
            }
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
