use super::*;

pub(super) const LICENSE: &str = include_str!("../../LICENSE");
pub const EXTENSIONS: [&str; 10] = [
    "pipit-addressables",
    "pipit-audio",
    "pipit-mod",
    "pipit-particles",
    "pipit-physics",
    "pipit-quickjs",
    "pipit-save",
    "pipit-ui",
    "pipit-css",
    "pipit-ui-macros",
];
pub(super) const ENGINES: [&str; 13] = [
    "pipit-engine",
    "pipit-full",
    "pipit-core",
    "pipit-ecs",
    "pipit-headless",
    "pipit-pshd",
    "pipit-gpu",
    "pipit-wgpu",
    "pipit-sdl",
    "pipit-2d",
    "pipit-window",
    "pipit-flow",
    "pipit-playback",
];

// Use the same cfg-aware parser as the graph audit, but a single package
// (not the whole engine or extension family) is the ownership domain here.
fn local_paths(file: &str, text: &str, dir: &str, entries: &BTreeSet<&str>) -> Result<()> {
    let path = format!("{dir}{file}");
    let packaged = |p: &str| p.strip_prefix(dir).is_some_and(|p| entries.contains(p));
    for (kind, target) in source::includes(&path, text) {
        ensure!(
            target.as_deref().is_some_and(packaged),
            "{file}: external or unpackaged {kind}!"
        );
    }
    if text.contains("path") {
        guards::package_modules(&path, text, dir, &packaged)?;
    }
    Ok(())
}
fn repository(s: &str) -> bool {
    let Ok(uri) = s.parse::<http::Uri>() else {
        return false;
    };
    uri.scheme_str() == Some("https")
        && s == "https://github.com/pipitry/pipit-engine"
        && uri.authority().is_some_and(|a| {
            !a.as_str().contains('@')
                && a.host()
                    .split('.')
                    .all(|label| re!(r"^[a-zA-Z0-9](?:[a-zA-Z0-9-]*[a-zA-Z0-9])?$").is_match(label))
        })
        && !uri.path().trim_matches('/').is_empty()
}
fn crates_io(dep: &Dep) -> bool {
    dep.registry.is_none()
        && match dep.source.as_deref() {
            Some("registry+https://github.com/rust-lang/crates.io-index") => dep.path.is_none(),
            None => dep.path.is_some(), // versioned workspace fallback checked below
            _ => false,
        }
}
/// Publication contract for one package directory.
pub struct Policy<'a> {
    pub dir: &'a str,

    pub pending: Option<&'a str>,
    pub edge: fn(&Package, &Dep) -> bool,
}

impl Policy<'_> {
    pub fn packaged(&self, name: &str, list: &str, files: &Files) -> Result<()> {
        let entries: BTreeSet<_> = list.lines().collect();
        let dir = format!("{}/", self.dir);
        for file in ["LICENSE", "README.md"] {
            ensure!(
                entries.contains(file),
                "{name}: missing packaged notice {file}"
            );
        }
        let entry = if name == "pipit-shaderc" {
            "src/main.rs"
        } else {
            "src/lib.rs"
        };
        ensure!(
            entries.contains(entry)
                && files
                    .get(&format!("{dir}{entry}"))
                    .is_some_and(|s| !source::masked(s, None).trim().is_empty()),
            "{name}: missing packaged target"
        );
        for file in files
            .keys()
            .filter_map(|p| p.strip_prefix(&dir))
            .filter(|p| {
                p.starts_with("src/")
                    || *p == "build.rs"
                    || p.ends_with(".slang")
                    || p.starts_with("benches/")
                    || p.starts_with("tests/")
                    || p.starts_with("examples/")
            })
        {
            if file.ends_with(".rs") {
                local_paths(file, &files[&format!("{dir}{file}")], &dir, &entries)?;
            }
            ensure!(entries.contains(file), "{name}: excluded source {file}");
        }
        Ok(())
    }
    pub fn publishable(&self, p: &Package, g: &Graph, files: &Files) -> Result<()> {
        let n = &p.name;
        let dir = self.dir;
        let manifest: toml::Value = toml::from_str(
            files
                .get(&format!("{dir}/Cargo.toml"))
                .context("missing manifest")?,
        )?;
        // Cargo infers README.md, a legacy edition and even version 0.0.0 for missing fields.
        // Require an intentional declaration (including workspace inheritance), then verify
        // the resolved values below rather than assuming every workspace has the same defaults.
        for field in [
            "version",
            "edition",
            "readme",
            "repository",
            "description",
            "rust-version",
        ] {
            ensure!(
                manifest["package"].get(field).is_some(),
                "{n}: missing package.{field}"
            );
        }
        let package = &manifest["package"];
        for key in ["description", "readme", "license-file", "homepage"] {
            ensure!(
                package
                    .get(key)
                    .and_then(toml::Value::as_str)
                    .is_some_and(|v| !v.trim().is_empty()),
                "{n}: explicit {key} required"
            );
        }
        for key in ["keywords", "categories", "exclude"] {
            ensure!(
                package
                    .get(key)
                    .and_then(toml::Value::as_array)
                    .is_some_and(|items| !items.is_empty()
                        && items
                            .iter()
                            .all(|s| s.as_str().is_some_and(|v| !v.trim().is_empty()))),
                "{n}: missing package.{key}"
            );
        }
        if self.pending.is_none() {
            ensure!(
                package.get("publish").and_then(toml::Value::as_bool) == Some(true),
                "{n}: explicit publish = true required"
            );
        }
        let present = |file: &str| {
            files
                .get(&format!("{dir}/{file}"))
                .is_some_and(|s| !s.trim().is_empty())
        };
        ensure!(
            p.manifest_path.ends_with(format!("{dir}/Cargo.toml"))
                && present("README.md")
                && p.readme.as_deref() == Some("README.md"),
            "{n}: package path/readme"
        );
        semver::Version::parse(&p.version)?;
        ensure!(
            p.edition == "2024"
                && p.rust_version.is_some()
                && p.repository.as_deref().is_some_and(repository)
                && manifest["package"]["repository"].as_str() == p.repository.as_deref()
                && p.description.as_ref().is_some_and(|s| !s.trim().is_empty()),
            "{n}: missing release metadata"
        );
        ensure!(
            package.get("license").is_none()
                && p.license.is_none()
                && package["license-file"].as_str() == Some("LICENSE")
                && p.license_file.as_deref() == Some("LICENSE")
                && files.get(&format!("{dir}/LICENSE")).map(String::as_str) == Some(LICENSE),
            "{n}: expected exact MITNC-1.0 license"
        );
        ensure!(
            package["homepage"].as_str() == p.repository.as_deref()
                && package["version"]
                    .get("workspace")
                    .and_then(toml::Value::as_bool)
                    == Some(true),
            "{n}: workspace version or homepage mismatch"
        );
        let blocked = p.publish.as_ref().is_some_and(Vec::is_empty);
        let bevy = p
            .dependencies
            .iter()
            .any(|d| !d.dev() && d.name.starts_with("bevy_"));
        ensure!(
            if let Some(pending) = self.pending {
                blocked
                    && package.get("publish").and_then(toml::Value::as_bool) == Some(false)
                    && p.metadata["pipit"]["release"] == pending
            } else {
                !bevy
                    && !blocked
                    && p.publish.as_ref().is_none_or(|v| v == &["crates-io"])
                    && if dir.starts_with("extensions/") {
                        p.metadata["pipit"]["release"] == "ready"
                    } else {
                        p.metadata["pipit"]["release"].is_null()
                    }
            },
            "{n}: missing or stale pending release state"
        );
        for d in &p.dependencies {
            ensure!(
                crates_io(d) && d.req != "*" && !d.req.is_empty() && (self.edge)(p, d),
                "{n}: unversioned, non-crates.io or forbidden dependency {}",
                d.name
            );
            if let Some(path) = &d.path {
                let dep = g.get(&d.name).context("non-workspace path dependency")?;
                ensure!(
                    path.join("Cargo.toml") == dep.manifest_path
                        && semver::VersionReq::parse(&d.req)?
                            .matches(&semver::Version::parse(&dep.version)?),
                    "{n}: version/path mismatch for {}",
                    d.name
                );
                ensure!(
                    blocked || !dep.publish.as_ref().is_some_and(Vec::is_empty),
                    "{n}: unpublished dependency {}",
                    d.name
                );
            }
        }
        Ok(())
    }
    pub fn check(&self, p: &Package, g: &Graph, files: &Files) -> Result<()> {
        self.publishable(p, g, files)?;
        self.package_list(&p.name, files)
    }
    pub fn package_list(&self, name: &str, files: &Files) -> Result<()> {
        let list = output(driver().args([
            "package",
            "--offline",
            "--locked",
            "--allow-dirty",
            "--list",
            "-p",
            name,
        ]))?;
        self.packaged(name, &list, files)
    }
}
fn core<'a>(_name: &str, dir: &'a str) -> Policy<'a> {
    Policy {
        dir,

        pending: None,
        edge,
    }
}
pub fn inventory(g: &Graph, files: &Files) -> Result<()> {
    use sha2::{Digest, Sha256};
    let template: toml::Value = toml::from_str(include_str!("../../workspace/manifest.toml"))?;
    let paths = template["packages"]
        .as_table()
        .context("missing export inventory")?;
    ensure!(
        paths.len() == 25 && g.len() == paths.len(),
        "unexpected workspace membership"
    );
    ensure!(
        files.get("LICENSE").map(String::as_str) == Some(LICENSE)
            && template["license-sha256"].as_str()
                == Some(&format!("{:x}", Sha256::digest(LICENSE))),
        "root MITNC-1.0 license mismatch"
    );
    let expected = paths
        .values()
        .filter_map(toml::Value::as_str)
        .map(|d| format!("{d}/Cargo.toml"))
        .collect::<BTreeSet<_>>();
    let actual = files
        .keys()
        .filter(|p| p.ends_with("/Cargo.toml"))
        .cloned()
        .collect::<BTreeSet<_>>();
    ensure!(
        actual == expected,
        "manifest inventory mismatch: {:?}",
        expected.symmetric_difference(&actual)
    );
    let version = &g.get("pipit-engine").context("missing facade")?.version;
    for (name, path) in paths {
        let p = g.get(name).context("missing workspace member")?;
        let dir = path.as_str().context("invalid directory")?;
        let internal = name == "pipit-xtask";
        ensure!(
            p.manifest_path.ends_with(format!("{dir}/Cargo.toml"))
                && p.license.is_none()
                && p.license_file.as_deref() == Some("LICENSE")
                && files.get(&format!("{dir}/LICENSE")).map(String::as_str) == Some(LICENSE)
                && p.publish.as_ref().is_some_and(Vec::is_empty) == internal,
            "{name}: wrong package, license or publish state"
        );
        if tool(name) {
            ensure!(
                p.targets.iter().any(|t| t.kind.iter().any(|k| k == "bin")),
                "{name}: missing binary"
            );
        }
        if internal {
            continue;
        }
        ensure!(p.version == *version, "{name}: release version drift");
        if !extensions::candidate(name) {
            core(name, dir).publishable(p, g, files)?;
        }
    }
    facade::inventory(&g["pipit-engine"])
}
pub fn publish(files: &Files, denied: &[&str]) -> Result<()> {
    with_graph(files, &metadata(Path::new("."))?, denied)
}
pub fn with_graph(files: &Files, g: &Graph, denied: &[&str]) -> Result<()> {
    inventory(g, files)?;
    isolation(files, g, denied)?;
    extensions::verify_disk(Path::new("."), files)?;
    extensions::inventory(Path::new("."), g, files)?;
    extensions::ownership(Path::new("."), g, files)?;
    closure::native(Path::new("."), denied)?;
    if g.keys().any(|n| extensions::candidate(n)) {
        closure::extensions::native(Path::new("."), denied, g)?;
    }
    packages(files, g)
}
/// Publication-specific checks after inventory, isolation and native closures
/// have succeeded on this same workspace (also guaranteed by arch::check).
pub fn packages(files: &Files, g: &Graph) -> Result<()> {
    extensions::package_lists(g, files)?;
    let mut count = 0;
    for p in g.values().filter(|p| pipit(&p.name)) {
        core(&p.name, &format!("crates/{}", p.name)).check(p, g, files)?;
        count += 1;
    }
    core("pipit-shaderc", "tools/pipit-shaderc").check(&g["pipit-shaderc"], g, files)?;
    count += 1;
    println!(
        "{count} engine manifests checked (metadata + native closures + static package lists; no upload)"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_unblocked_manifest_requires_explicit_publish() {
        let g = workspace_graph();
        let mut checked = 0;
        for p in g
            .values()
            .filter(|p| pipit(&p.name) && !p.publish.as_ref().is_some_and(Vec::is_empty))
        {
            let dir = format!("crates/{}", p.name);
            let path = format!("{dir}/Cargo.toml");
            let mut files: Files = ["README.md", "LICENSE"]
                .map(|f| (format!("{dir}/{f}"), LICENSE.into()))
                .into();
            files.insert(path.clone(), fs::read_to_string(&p.manifest_path).unwrap());
            core(&p.name, &dir).publishable(p, g, &files).unwrap();
            let edited = files[&path].replacen("publish = true", "", 1);
            assert_ne!(edited, files[&path]);
            files.insert(path, edited);
            assert_eq!(
                core(&p.name, &dir)
                    .publishable(p, g, &files)
                    .unwrap_err()
                    .to_string(),
                format!("{}: explicit publish = true required", p.name)
            );
            checked += 1;
        }
        assert_eq!(checked, ENGINES.len());
    }

    #[test]
    fn missing_metadata_and_unversioned_paths() {
        let g = workspace_graph();
        let p = &mut g["pipit-headless"].clone();
        let dir = "crates/pipit-headless";
        let mut files: Files = ["README.md", "LICENSE"]
            .map(|f| (format!("crates/pipit-headless/{f}"), LICENSE.into()))
            .into();
        files.insert(
            "crates/pipit-headless/Cargo.toml".into(),
            fs::read_to_string(&p.manifest_path).unwrap(),
        );
        core(&p.name, dir).publishable(p, g, &files).unwrap();
        let path = "crates/pipit-headless/Cargo.toml";
        let original = files[path].clone();
        for field in [
            "description",
            "readme",
            "license-file",
            "homepage",
            "repository",
            "keywords",
            "categories",
            "exclude",
            "version.workspace",
            "rust-version",
        ] {
            let edited = original
                .lines()
                .filter(|l| !l.starts_with(&format!("{field} =")))
                .collect::<Vec<_>>()
                .join("\n");
            files.insert(path.into(), edited);
            assert!(
                core(&p.name, dir).publishable(p, g, &files).is_err(),
                "missing {field}"
            );
        }
        files.insert(path.into(), original);
        p.publish = Some(vec!["private".into()]);
        assert!(core(&p.name, dir).publishable(p, g, &files).is_err());
        p.publish = Some(vec!["crates-io".into()]);
        core(&p.name, dir).publishable(p, g, &files).unwrap();
        p.dependencies[0].registry = Some("https://private.invalid".into());
        assert!(core(&p.name, dir).publishable(p, g, &files).is_err());
        p.dependencies[0].registry = None;
        p.dependencies[0].source = Some("git+https://example.org/lib".into());
        assert!(core(&p.name, dir).publishable(p, g, &files).is_err());
        p.dependencies[0].source = g[&p.name].dependencies[0].source.clone();
        p.dependencies[0].req = "*".into();
        assert!(core(&p.name, dir).publishable(p, g, &files).is_err());
        p.dependencies[0].req = g[&p.name].dependencies[0].req.clone();
        p.description = None;
        assert!(core(&p.name, dir).publishable(p, g, &files).is_err());
    }
    #[test]
    fn packaged_paths_stay_local() {
        for statement in [
            r#"#[path="../../sibling.rs"] mod x;"#,
            r#"include!("../../lib.rs");"#,
            r#"const A:&str=include_str!(r"../../note");"#,
            r#"const B:&[u8]=include_bytes!("../../bin");"#,
        ] {
            for dir in ["src", "tests", "benches", "examples"] {
                let p = format!("{dir}/probe.rs");
                let files = Files::from([
                    (
                        "crates/pipit-engine/src/lib.rs".into(),
                        "pub fn ok() {}".into(),
                    ),
                    (format!("crates/pipit-engine/{p}"), statement.into()),
                ]);
                let list = format!("src/lib.rs\nLICENSE\nREADME.md\n{p}");
                assert!(
                    core("pipit-engine", "crates/pipit-engine")
                        .packaged("pipit-engine", &list, &files)
                        .is_err(),
                    "{statement}"
                );
            }
        }
    }
    #[test]
    fn repository_and_sources() {
        for bad in [
            "https:///",
            "https:///lib",
            "https://other.invalid/lib",
            "https://example.org/other/lib",
            "http://example.org/lib",
            "https://bad host/lib",
        ] {
            assert!(!repository(bad), "{bad}");
        }
        let f = Files::from([(
            "crates/pipit-engine/src/lib.rs".into(),
            "pub fn ok() {}".into(),
        )]);
        let policy = core("pipit-engine", "crates/pipit-engine");
        for missing in ["src/lib.rs", "README.md", "LICENSE"] {
            let list = "src/lib.rs\nREADME.md\nLICENSE".replace(missing, "");
            assert!(policy.packaged("pipit-engine", &list, &f).is_err());
        }
    }
    #[test]
    fn reject_drift_missing_members_and_orphan_manifests() {
        let mut graph = workspace_graph().clone();
        let mut files = Files::from([("LICENSE".into(), LICENSE.into())]);
        for p in graph.values() {
            let path = p
                .manifest_path
                .strip_prefix(Path::new("../..").canonicalize().unwrap())
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            files.insert(path.replace("Cargo.toml", "LICENSE"), LICENSE.into());
            files.insert(path.replace("Cargo.toml", "README.md"), p.name.clone());
            files.insert(path, fs::read_to_string(&p.manifest_path).unwrap());
        }
        inventory(&graph, &files).unwrap();
        for path in [
            "LICENSE",
            "tools/pipit-shaderc/LICENSE",
            "extensions/pipit-ui/LICENSE",
            "crates/pipit-ecs/LICENSE",
        ] {
            files.insert(path.into(), format!("{LICENSE} "));
            assert!(inventory(&graph, &files).is_err());
            files.insert(path.into(), LICENSE.into());
        }
        let orphan = "tools/pipit-shaderc/probe/Cargo.toml";
        files.insert(orphan.into(), String::new());
        assert!(inventory(&graph, &files).is_err());
        files.remove(orphan);
        graph.remove("pipit-headless");
        assert!(inventory(&graph, &files).is_err());
    }
}
