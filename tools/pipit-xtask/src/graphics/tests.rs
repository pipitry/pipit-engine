use super::*;
fn workspace_lock() -> Vec<Value> {
    toml::from_str::<Value>(&fs::read_to_string("../../Cargo.lock").unwrap()).unwrap()["package"]
        .as_array()
        .unwrap()
        .clone()
}
#[test]
fn lock_ownership_and_orphans() {
    let entries = workspace_lock();
    lock(&entries).unwrap();
    for name in ["pipit-sdl", "pipit-engine", "pipit-ui", "serde_json"] {
        for dep in ["wgpu", "pollster", "raw-window-handle", "naga", "wgpu-core"] {
            if name == "pipit-sdl" && dep == RWH {
                continue;
            }
            let mut bad = entries.clone();
            bad.iter_mut()
                .find(|p| p["name"].as_str() == Some(name))
                .unwrap()["dependencies"]
                .as_array_mut()
                .unwrap()
                .push(dep.into());
            assert!(lock(&bad).is_err(), "{name} -> {dep}");
        }
    }
    for name in ["wgpu", "naga", "pollster"] {
        let mut bad = entries.clone();
        let p = bad
            .iter_mut()
            .find(|p| p["name"].as_str() == Some(name))
            .unwrap();
        p["version"] = "99.0.0".into();
        assert!(lock(&bad).is_err());
    }
    let mut bad = entries.clone();
    let mut duplicate = bad
        .iter()
        .find(|p| p["name"].as_str() == Some("wgpu"))
        .unwrap()
        .clone();
    duplicate["source"] = "git+https://invalid.example".into();
    bad.push(duplicate);
    assert!(lock(&bad).is_err());
    let mut bad = entries.clone();
    bad.retain(|p| p["name"].as_str() != Some("pipit-wgpu"));
    assert!(lock(&bad).is_err());
}
#[test]
fn precise_manifest_authority() {
    let valid = "[dependencies]\nwgpu={workspace=true}";
    let manifest = fs::read_to_string("../../crates/pipit-wgpu/Cargo.toml").unwrap();
    arch::check_tables(PATH, &toml::from_str(&manifest).unwrap()).unwrap();
    for dep in ["wgpu.workspace = true", "pollster.workspace = true"] {
        assert!(
            arch::check_tables(PATH, &toml::from_str(&manifest.replace(dep, "")).unwrap()).is_err()
        );
    }
    for text in [
        valid.replace("dependencies", "dev-dependencies"),
        valid.replace("dependencies", "build-dependencies"),
        valid.replace("dependencies", "target.'cfg(unix)'.dependencies"),
        valid.replace("wgpu={", "other={package='wgpu',"),
        valid.replace("true}", "true,optional=true}"),
        valid.replace("true}", "true,features=['gles']}"),
        valid.replace("true}", "true,features=['webgpu']}"),
    ] {
        assert!(
            arch::check_tables(PATH, &toml::from_str(&text).unwrap()).is_err(),
            "{text}"
        );
    }
    for owner in [
        "crates/pipit-gpu/Cargo.toml",
        "extensions/pipit-ui/Cargo.toml",
        "crates/pipit-sdl/Cargo.toml",
    ] {
        assert!(arch::check_tables(owner, &toml::from_str(valid).unwrap()).is_err());
    }
}
#[test]
fn wgsl_paths_are_exact() {
    assert!(wgsl("crates/pipit-wgpu/src/shaders/mipmap.wgsl"));
    assert!(wgsl("crates/pipit-wgpu/src/shaders/blit.wgsl"));
    for path in [
        "test.wgsl",
        "crates/pipit-wgpu/src/shaders/Mipmap.wgsl",
        "crates/pipit-wgpu/src/shaders/mipmap.WGSL",
        "crates/pipit-wgpu/src/shaders/../mipmap.wgsl",
        "crates/pipit-wgpu/src/shaders/arbitrary.wgsl",
    ] {
        assert!(!wgsl(path));
    }
}
