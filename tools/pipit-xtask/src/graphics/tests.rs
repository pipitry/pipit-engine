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
fn workspace_upgrade_does_not_repin_graphics() {
    let mut entries = workspace_lock();
    let upgraded = "0.2.0";
    for entry in &mut entries {
        if entry.get("source").is_none() {
            entry["version"] = upgraded.into();
        }
    }
    lock_at(&entries, upgraded).unwrap();
    for (name, flags) in [
        (OWNER, ""),
        (OWNER, "default"),
        ("pipit-gpu", ""),
        ("pipit-pshd", "portable"),
    ] {
        assert_eq!(
            row_at(OWNER, name, Some(upgraded), flags, upgraded),
            Some(true)
        );
        assert_eq!(
            row_at(OWNER, name, Some("0.2.1"), flags, upgraded),
            Some(false)
        );
        for (field, value) in [("version", "0.2.1"), ("source", REGISTRY)] {
            let mut drift = entries.clone();
            drift
                .iter_mut()
                .find(|p| p["name"].as_str() == Some(name))
                .unwrap()
                .as_table_mut()
                .unwrap()
                .insert(field.into(), value.into());
            assert!(
                lock_at(&drift, upgraded)
                    .unwrap_err()
                    .to_string()
                    .contains("invalid workspace identity")
            );
        }
    }
    assert_eq!(
        row_at(OWNER, "wgpu", Some(upgraded), "", upgraded),
        Some(false)
    );
}

#[test]
fn removing_one_of_several_authorized_edges_is_not_a_subset_exception() {
    let mut entries = workspace_lock();
    let parents = entries
        .iter_mut()
        .find(|p| p["name"].as_str() == Some("pipit-sdl"))
        .unwrap();
    let deps = parents["dependencies"].as_array_mut().unwrap();
    let i = deps.iter().position(|v| v.as_str() == Some(RWH)).unwrap();
    deps.remove(i);
    assert!(
        lock(&entries)
            .unwrap_err()
            .to_string()
            .contains("incoming graphics edge raw-window-handle")
    );
}

#[test]
fn same_field_count_cannot_mask_missing_graphics_keys() -> Result<()> {
    for (name, fields) in [
        ("pollster", "version = '1.0.3', features = []"),
        ("pollster", "default-features = false, features = []"),
        (
            "wgpu",
            "version = '=31.0.1', features = [], optional = false",
        ),
        (
            "wgpu",
            "default-features = false, features = [], optional = false",
        ),
    ] {
        let manifest = format!("[workspace.dependencies]\n{name} = {{ {fields} }}");
        let bad = toml::from_str::<Value>(&manifest)?;
        assert_eq!(
            arch::check_tables("Cargo.toml", &bad)
                .unwrap_err()
                .to_string(),
            format!("Cargo.toml: forbidden {name}")
        );
    }
    for (missing, text) in [("version", "name = 'wgpu'"), ("name", "version = '31.0.1'")] {
        let entry = toml::from_str::<Value>(text)?;
        assert_eq!(
            identity(&entry).unwrap_err().to_string(),
            format!("missing lock {missing}")
        );
    }
    Ok(())
}

#[test]
fn precise_manifest_authority() {
    let manifest = fs::read_to_string("../../crates/pipit-wgpu/Cargo.toml").unwrap();
    let valid: Value = toml::from_str(&manifest).unwrap();
    arch::check_tables(PATH, &valid).unwrap();
    let mutate = |replacement: &str| {
        let text = manifest.replace("wgpu.workspace = true", replacement);
        assert_ne!(text, manifest);
        toml::from_str::<Value>(&text).unwrap()
    };
    for (spec, reason) in [
        (
            "other={workspace=true,package='wgpu'}",
            "wgpu dependency rename: other",
        ),
        (
            "wgpu={workspace=true,optional=true}",
            "optional wgpu dependency: wgpu",
        ),
        (
            "wgpu={workspace=true,features=['gles']}",
            "wgpu features must be inherited: gles",
        ),
        (
            "wgpu={workspace=true,features=['webgpu']}",
            "wgpu features must be inherited: webgpu",
        ),
        (
            "wgpu={workspace=true,features=['static-dxc']}",
            "wgpu features must be inherited: static-dxc",
        ),
    ] {
        let bad = mutate(spec);
        assert_eq!(bad["dependencies"].as_table().unwrap().len(), 6);
        assert_eq!(
            arch::check_tables(PATH, &bad).unwrap_err().to_string(),
            reason
        );
    }
    for dep in ["wgpu", "pollster"] {
        let mut bad = valid.clone();
        bad["dependencies"].as_table_mut().unwrap().remove(dep);
        assert!(arch::check_tables(PATH, &bad).is_err());
    }
    for table in [
        "dev-dependencies",
        "build-dependencies",
        "target.'cfg(unix)'.dependencies",
    ] {
        let text = format!(
            "{}\n[{table}]\nwgpu.workspace = true",
            manifest.replace("wgpu.workspace = true", "")
        );
        let bad: Value = toml::from_str(&text).unwrap();
        assert!(arch::check_tables(PATH, &bad).is_err());
    }
    for owner in [
        "crates/pipit-gpu/Cargo.toml",
        "extensions/pipit-ui/Cargo.toml",
        "crates/pipit-sdl/Cargo.toml",
    ] {
        assert!(arch::check_tables(owner, &valid).is_err());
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
