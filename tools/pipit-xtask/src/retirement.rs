//! Both the embedding repository and a physical export use these checks.
use crate::*;
use toml::Value;

pub fn retired(name: &str) -> bool {
    re!(include_str!("retired.regex").trim()).is_match(name)
        || re!(r"^(naga|spirv)($|[-_])").is_match(name)
        || shader::restricted(name)
        || graphics::restricted(name)
}
fn lock(files: &Files, path: &str, denied: fn(&str) -> bool) -> Result<()> {
    let doc: Value = toml::from_str(files.get(path).with_context(|| format!("missing {path}"))?)
        .with_context(|| format!("invalid {path}"))?;
    ensure!(
        doc.get("version").and_then(Value::as_integer) == Some(4),
        "{path}: invalid lock version"
    );
    let entries = doc
        .get("package")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty())
        .with_context(|| format!("{path}: empty package inventory"))?;
    for entry in entries {
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .with_context(|| format!("{path}: malformed package"))?;
        ensure!(
            entry
                .get("version")
                .and_then(Value::as_str)
                .is_some_and(|v| semver::Version::parse(v).is_ok()),
            "{path}: invalid package version for {name}"
        );
        if name == "pipit-gpu" {
            ensure!(
                entry.get("source").is_none()
                    && entry
                        .get("dependencies")
                        .and_then(Value::as_array)
                        .is_some_and(
                            |deps| deps.len() == 1 && deps[0].as_str() == Some("pipit-pshd")
                        ),
                "{path}: invalid graphics contract lock edges"
            );
        }
        ensure!(
            !denied(name) || shader::restricted(name) || graphics::restricted(name),
            "{path}: retired package {name}"
        );
    }
    graphics::lock(entries)
}
pub fn obsolete(owner: &str, flag: &str) -> bool {
    matches!(
        flag,
        "bevy-compat" | "window-host" | "separate-attachments" | "render"
    ) || flag == "gpu" && !matches!(owner,"pipit-sdl"|"pipit-2d"|"pipit-ui"|"pipit-particles"|"pipit-engine"|"pipit-full")
        || matches!(flag,"wgpu"|"wgpu-native") && !matches!(owner,"pipit-engine"|"pipit-full")
        // The scripting VM is unrelated to the retired rendering backend.
        || flag == "runtime" && owner != "pipit-quickjs"
}
pub fn check(files: &Files, extensions: bool) -> Result<()> {
    check_with(files, extensions, arch::banned)
}
pub fn check_with(files: &Files, extensions: bool, denied: fn(&str) -> bool) -> Result<()> {
    lock(files, "Cargo.lock", denied)?;
    let mut required = BTreeSet::from(["pipit-engine", "pipit-2d", "pipit-window"]);
    if extensions {
        required.extend(arch::publish::EXTENSIONS);
    }
    for (path, s) in files {
        ensure!(
            !path.to_ascii_lowercase().ends_with(".wgsl") || graphics::wgsl(path),
            "obsolete shader {path}"
        );
        if !path.ends_with("Cargo.toml") {
            continue;
        }
        let doc: Value = toml::from_str(s).with_context(|| format!("{path}: invalid manifest"))?;
        arch::tables_with(path, &doc, denied)?;
        let Some(pkg) = doc.get("package") else {
            continue;
        };
        let name = pkg
            .get("name")
            .and_then(Value::as_str)
            .context("package name")?;
        if let Some(features) = doc.get("features").and_then(Value::as_table) {
            for flag in features.keys() {
                ensure!(!obsolete(name, flag), "{path}: retired feature {flag}");
            }
        }
        let pending = pkg
            .get("metadata")
            .and_then(|v| v.get("pipit"))
            .and_then(|v| v.get("release"));
        ensure!(
            if path.starts_with("extensions/") {
                pending.and_then(Value::as_str) == Some("ready")
            } else {
                pending.is_none()
            },
            "{path}: unexpected release state"
        );
        if required.remove(name) {
            ensure!(
                pkg.get("publish").and_then(Value::as_bool) == Some(true),
                "{path}: explicit publish policy required"
            );
        }
    }
    ensure!(required.is_empty(), "missing manifests {required:?}");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contract_lock_cannot_hide_a_driver() {
        let check = |deps: &str| {
            let data = format!(
                "version=4\n[[package]]\nname='pipit-gpu'\nversion='{version}'\ndependencies=[{deps}]\n[[package]]\nname='pipit-pshd'\nversion='{version}'",
                version = graphics::WORKSPACE
            );
            lock(
                &Files::from([("Cargo.lock".into(), data)]),
                "Cargo.lock",
                retired,
            )
        };
        check("'pipit-pshd'").unwrap();
        for deps in ["", "'pipit-sdl'", "'pipit-pshd','driver'"] {
            assert!(check(deps).is_err());
        }
    }

    #[test]
    fn lock_mutations() {
        for near in [
            "ashtray",
            "glowing",
            "nagasaki",
            "accesskitchen",
            "bevyish",
            "x11rbish",
        ] {
            assert!(!retired(near));
        }
        {
            let path = "Cargo.lock";
            assert!(lock(&Files::new(), path, retired).is_err());
            let run = |s: &str| lock(&Files::from([(path.into(), s.into())]), path, retired);
            for bad in [
                "",
                "[[",
                "version=4\npackage=[]",
                "version=4\npackage=[{}]",
                "version=4\npackage=[{name=3}]",
                "version=4\npackage=[{name='pipit'}]",
                "version=4\npackage=[{name='pipit', version='bogus'}]",
            ] {
                assert!(run(bad).is_err());
            }
            for base in [
                "bevy",
                "naga",
                "wgpu",
                "rodio",
                "winit",
                "cpal",
                "parley",
                "wayland-client",
                "naga_oil",
                "raw-window-handle",
                "raw_window_handle",
                "symphonia-core",
                "ash",
                "vello",
                "kira",
                "glow",
                "glutin",
                "khronos-egl",
                "smithay-client-toolkit",
                "x11rb-protocol",
                "gilrs-core",
                "cosmic-text",
                "accesskit_macos",
            ] {
                let table = format!(
                    "[target.'cfg(windows)'.dev-dependencies]\nprobe={{package='{base}',version='1'}}"
                );
                assert!(
                    arch::check_tables("fixture", &toml::from_str(&table).unwrap()).is_err(),
                    "{base}"
                );
                for suffix in ["", if base == "bevy" { "_ecs" } else { "-sys" }] {
                    assert!(
                        run(&format!(
                            "version=4\n[[package]]\nname='safe'\nversion='1.0.0'\n[[package]]\nname='{base}{suffix}'\nversion='1.0.0'"
                        ))
                        .is_err()
                    );
                }
                assert!(
                    run(&format!(
                        "version=4\n[[package]]\nname='unrelated{base}ish'\nversion='1.0.0'"
                    ))
                    .is_ok()
                );
            }
        }
    }
    #[test]
    fn manifest_mutations() {
        let mut files = Files::new();
        {
            let path = "Cargo.lock";
            files.insert(
                path.into(),
                format!(
                    "version=4\n[[package]]\nname='pipit-engine'\nversion='{}'",
                    graphics::WORKSPACE
                ),
            );
        }
        for name in ["pipit-engine", "pipit-window", "pipit-2d"] {
            files.insert(
                format!("{name}/Cargo.toml"),
                format!("[package]\nname='{name}'\npublish=true\n"),
            );
        }
        check(&files, false).unwrap();
        for flag in [
            "gpu",
            "bevy-compat",
            "runtime",
            "render",
            "window-host",
            "separate-attachments",
        ] {
            let mut f = files.clone();
            f.get_mut("pipit-window/Cargo.toml")
                .unwrap()
                .push_str(&format!("[features]\n{flag}=[]"));
            assert!(check(&f, false).is_err());
        }
        let mut bad = files.clone();
        bad.insert("bad.wgsl".into(), String::new());
        assert!(check(&bad, false).is_err());
        for value in ["false", "[]"] {
            let mut bad = files.clone();
            bad.insert(
                "pipit-engine/Cargo.toml".into(),
                format!("[package]\nname='pipit-engine'\npublish={value}"),
            );
            assert!(check(&bad, false).is_err());
        }
    }
    #[test]
    fn release_state_must_be_ready() {
        let mut files = Files::from([(
            "Cargo.lock".into(),
            format!(
                "version=4\n[[package]]\nname='pipit-engine'\nversion='{}'",
                graphics::WORKSPACE
            ),
        )]);
        for name in ["pipit-engine", "pipit-window", "pipit-2d"] {
            files.insert(
                format!("{name}/Cargo.toml"),
                format!("[package]\nname='{name}'\npublish=true"),
            );
        }
        for name in arch::publish::EXTENSIONS {
            files.insert(
                format!("extensions/{name}/Cargo.toml"),
                format!("[package]\nname='{name}'\npublish=true\nmetadata.pipit.release='ready'"),
            );
        }
        check(&files, true).unwrap();
        let path = "extensions/pipit-mod/Cargo.toml";
        files.insert(path.into(), files[path].replace("ready", "blocked"));
        assert!(check(&files, true).is_err());
    }
}
