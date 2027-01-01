use super::*;

#[test]
fn locked_shader_closure_is_not_shared_with_another_owner() {
    let lockfile = fs::read_to_string("../../Cargo.lock").unwrap();
    let doc: Value = toml::from_str(&lockfile).unwrap();
    let entries = doc["package"].as_array().unwrap();
    lock(entries).unwrap();
    for name in [
        "pipit-engine",
        "pipit-sdl",
        "pipit-ui",
        "serde_json",
        "pipit-xtask",
    ] {
        for edge in [
            "naga",
            "naga-types",
            "spirv",
            "pipit-shaderc",
            "half",
            "hashbrown 0.15.5",
        ] {
            let mut bad = entries.clone();
            let owner = bad
                .iter_mut()
                .find(|p| p["name"].as_str() == Some(name))
                .unwrap();
            owner["dependencies"]
                .as_array_mut()
                .unwrap()
                .push(Value::from(edge));
            assert!(lock(&bad).is_err(), "{name} -> {edge}");
        }
    }
    for (field, value) in [("version", "31.0.2"), ("source", "git+file:local")] {
        let mut bad = entries.clone();
        let compiler = bad
            .iter_mut()
            .find(|p| p["name"].as_str() == Some("naga"))
            .unwrap();
        compiler[field] = Value::from(value);
        assert!(lock(&bad).is_err());
    }
}

#[test]
fn manifests_do_not_grant_alias_or_target_exceptions() {
    let check = |path: &str, text: &str| arch::check_tables(path, &toml::from_str(text).unwrap());
    let naga = "naga={workspace=true,features=['spv-in','wgsl-in','wgsl-out']}";
    let valid = format!("[dependencies]\n{naga}");
    check(MANIFEST, &valid).unwrap();
    check("other", "[features]\ncodec=['codec-lib/encode']").unwrap();
    for bad in [
        valid.replace("wgsl-out", "msl-out"),
        valid.replace("naga={", "alias={package='naga',"),
        valid.replace("workspace=true", "workspace=true,optional=true"),
        valid.replace("dependencies", "dev-dependencies"),
        valid.replace("dependencies", "target.'cfg(unix)'.dependencies"),
    ] {
        assert!(check(MANIFEST, &bad).is_err());
    }
    for path in [
        "crates/pipit-engine/Cargo.toml",
        "extensions/pipit-alpha/Cargo.toml",
        "crates/pipit-sdl/Cargo.toml",
    ] {
        assert!(check(path, &valid).is_err());
        for feature in ["encode", "portable"] {
            let alias =
                "[target.'cfg(unix)'.build-dependencies]\nhidden={package='pipit-pshd',version='1'";
            assert!(check(path, &format!("{alias},features=['{feature}']}}")).is_err());
            assert!(
                check(
                    path,
                    &format!("{alias}}}\n[features]\nx=['hidden?/{feature}']")
                )
                .is_err()
            );
        }
    }
}

#[test]
fn resolved_rows_cannot_borrow_shaderc_authority() {
    for root in [
        "pipit-engine",
        "pipit-gpu",
        "pipit-sdl",
        "pipit-alpha",
        "pipit-xtask",
    ] {
        let base = format!("{root} v0|\npipit-pshd v0|");
        let check = |rows: &str| closure::audit(root, "all", rows, |_, _| false).map(drop);
        check(&base).unwrap();
        for row in [
            "pipit-pshd v0|encode",
            "pipit-pshd v0|portable (*)",
            "pipit-shaderc v0|",
            "naga v31.0.1|spv-in,wgsl-in,wgsl-out",
            "spirv v0.4.0+sdk-1.4.341.0|",
            "naga-types v31.0.1|",
        ] {
            assert!(check(&format!("{base}\n{row}")).is_err(), "{root} -> {row}");
        }
    }
    let good = closure::tree(Path::new("../.."), COMPILER, "all", "all").unwrap();
    let check = |rows: &str| closure::validate(COMPILER, "all", "all", rows);
    check(&good).unwrap();
    for bad in [
        good.replace("spv-in,", ""),
        good.replace("wgsl-out", "wgsl-out,msl-out"),
        good.replace("naga v31.0.1", "naga v31.0.2"),
        good.replace("encode,portable", "encode"),
    ] {
        assert!(check(&bad).is_err());
    }
}
