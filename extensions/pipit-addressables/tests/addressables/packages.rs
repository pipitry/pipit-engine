use super::*;

#[test]
fn platform_filtering_outputs_one_pak_per_nonempty_group_without_stale_platform_files() {
    let fixture = Fixture::new();
    for path in [
        "common.blob",
        "hint.blob",
        "mobile.blob",
        "desktop.blob",
        "web.blob",
    ] {
        fixture.write(path, path.as_bytes());
    }
    fixture.write("mobile.blob.meta", b"mobile metadata");
    let config = xml(r#"
      <group name="common" compression="zstd">
        <asset address="shared" path="common.blob" platforms="*"/>
        <asset address="touch-hint" path="hint.blob" platforms="android,ios"/>
      </group>
      <group name="mobile" compression="lz4">
        <asset address="controls" path="mobile.blob" platforms="android,ios"/>
      </group>
      <group name="desktop" compression="stored">
        <asset address="controls" path="desktop.blob" platforms="windows,macos,linux"/>
      </group>
      <group name="web" compression="zstd">
        <asset address="controls" path="web.blob" platforms="web"/>
      </group>
    "#);
    // 同一输出目录依次切换平台，旧目录引用的其他平台包也必须移走。
    for platform in [
        Platform::Android,
        Platform::Macos,
        Platform::Ios,
        Platform::Windows,
        Platform::Linux,
        Platform::Web,
    ] {
        let report = fixture.build_for(&config, platform);
        assert_eq!(report.groups.len(), 2);
        assert_eq!(fs::read_dir(fixture.0.join("packs")).unwrap().count(), 3);
        let catalog = AssetCatalog::open(&report.catalog).unwrap();
        assert_eq!(catalog.platform(), platform);
        assert_eq!(catalog.read("common.blob").unwrap(), b"common.blob");
        let target = match platform {
            Platform::Android | Platform::Ios => "mobile.blob",
            Platform::Web => "web.blob",
            _ => "desktop.blob",
        };
        assert_eq!(catalog.addresses()["controls"], target);
        for path in ["mobile.blob", "desktop.blob", "web.blob"] {
            assert_eq!(catalog.files().contains_key(path), path == target);
            if path != target {
                assert!(catalog.read(path).is_err());
            }
        }
        let mobile = target == "mobile.blob";
        assert_eq!(catalog.files().contains_key("hint.blob"), mobile);
        assert_eq!(catalog.files().contains_key("mobile.blob.meta"), mobile);
        assert_eq!(catalog.addresses().contains_key("touch-hint"), mobile);
        assert_eq!(catalog.files().len(), if mobile { 4 } else { 2 });
        for group in &report.groups {
            let pack = AssetPack::open(&group.pak).unwrap();
            assert_eq!(pack.entries().len(), group.stats.files);
            for path in pack.entries().keys() {
                assert_eq!(catalog.files()[path], group.name);
                assert_eq!(
                    pack.read(path).unwrap(),
                    fs::read(fixture.0.join("assets").join(path)).unwrap()
                );
            }
        }
    }
}

#[test]
fn excluded_assets_are_not_opened_and_completely_filtered_builds_are_empty() {
    let fixture = Fixture::new();
    fixture.write("mobile.blob", b"mobile");
    let config = xml(r#"<group name="mobile" compression="zstd">
        <asset address="touch" path="mobile.blob" platforms="android,ios"/>
      </group>"#);
    let mobile = fixture.build_for(&config, Platform::Android);
    assert_eq!(mobile.groups.len(), 1);
    fs::remove_file(fixture.0.join("assets/mobile.blob")).unwrap();
    let desktop = fixture.build_for(&config, Platform::Macos);
    assert!(desktop.groups.is_empty());
    assert_eq!(fs::read_dir(fixture.0.join("packs")).unwrap().count(), 1);
    let catalog = AssetCatalog::open(&desktop.catalog).unwrap();
    assert!(catalog.files().is_empty());
    assert!(catalog.addresses().is_empty());
}

#[test]
fn selected_address_collisions_and_cross_group_file_duplicates_are_rejected() {
    let fixture = Fixture::new();
    fixture.write("a.blob", b"a");
    fixture.write("b.blob", b"b");
    let variants = r#"
      <group name="mobile" compression="lz4">
        <asset address="same" path="a.blob" platforms="android,ios"/>
      </group>
      <group name="desktop" compression="lz4">
        <asset address="same" path="b.blob" platforms="macos"/>
      </group>"#;
    fixture.build(&xml(variants));
    let duplicate_address = xml(&variants.replace("android,ios", "macos"));
    let duplicate_file = xml(&variants
        .replace("android,ios", "macos")
        .replace("b.blob", "a.blob")
        .replace("address=\"same\"", ""));
    for config in [duplicate_address, duplicate_file] {
        assert!(
            build_catalog(
                fixture.0.join("assets"),
                &config,
                fixture.0.join("packs"),
                Platform::Macos
            )
            .is_err()
        );
    }
    assert!(
        BuildConfig::from_xml(
            &format!("<addressables version=\"1\">{variants}</addressables>")
                .replace("name=\"desktop\"", "name=\"mobile\"")
        )
        .is_err()
    );
}

#[test]
fn failure_while_packing_later_group_preserves_published_build() {
    let fixture = Fixture::new();
    fixture.write("a.blob", b"original");
    let report = fixture.build(&one_group(&["a.blob"], Compression::Zstd));
    let catalog_bytes = fs::read(&report.catalog).unwrap();
    let pack_bytes = fs::read(&report.groups[0].pak).unwrap();
    fixture.write("a.blob", b"changed");
    let oversized = fs::File::create(fixture.0.join("assets/large.blob")).unwrap();
    oversized
        .set_len(pipit_addressables::pack::MAX_ASSET_SIZE + 1)
        .unwrap();
    let config = xml(r#"
      <group name="first" compression="lz4"><asset path="a.blob"/></group>
      <group name="last" compression="zstd"><asset path="large.blob"/></group>"#);
    assert!(
        build_catalog(
            fixture.0.join("assets"),
            &config,
            fixture.0.join("packs"),
            Platform::Macos
        )
        .is_err()
    );
    assert_eq!(fs::read(&report.catalog).unwrap(), catalog_bytes);
    assert_eq!(fs::read(&report.groups[0].pak).unwrap(), pack_bytes);
    assert_eq!(fs::read_dir(fixture.0.join("packs")).unwrap().count(), 2);
}

#[test]
fn catalog_rejects_invalid_routes_and_detects_mismatched_pack_on_demand() {
    let fixture = Fixture::new();
    fixture.write("a.blob", b"content");
    let report = fixture.build(&one_group(&["a.blob"], Compression::Zstd));
    let original = fs::read_to_string(&report.catalog).unwrap();
    for invalid in [
        original.replace("catalog", "wrong"),
        original.replace("version=\"1\"", "version=\"2\""),
        original.replace("platform=\"macos\"", "platform=\"*\""),
        original.replace("path=\"a.blob\"", "path=\"../a.blob\""),
        original.replace("pak=\"", "pak=\"../"),
    ] {
        fs::write(&report.catalog, invalid).unwrap();
        assert!(AssetCatalog::open(&report.catalog).is_err());
    }
    fs::write(
        &report.catalog,
        original.replace("a.blob", "different.blob"),
    )
    .unwrap();
    let catalog = AssetCatalog::open(&report.catalog).unwrap();
    assert!(catalog.read("different.blob").is_err());
}

#[test]
fn round_trip_is_deterministic_and_stores_incompressible_files() {
    let fixture = Fixture::new();
    let repeated = vec![42; 131_072];
    let mut state = 12345_u32;
    let noise: Vec<u8> = (0..16_384)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    fixture.write("角色/动画.blob", &repeated);
    fixture.write("noise.blob", &noise);
    fixture.write("empty.blob", &[]);
    for compression in [Compression::Stored, Compression::Lz4, Compression::Zstd] {
        let mut config = one_group(&["角色/动画.blob", "noise.blob", "empty.blob"], compression);
        config.groups[0].assets[0].address = Some("hero".into());
        let first = fixture.build(&config);
        assert!(!first.groups[0].reused, "压缩配置变化必须重建");
        let original = fs::read(&first.groups[0].pak).unwrap();
        let original_catalog = fs::read(&first.catalog).unwrap();
        let untouched = std::time::UNIX_EPOCH + Duration::from_secs(1);
        for path in [&first.groups[0].pak, &first.catalog] {
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(untouched)
                .unwrap();
        }
        let second = fixture.build(&config);
        assert!(second.groups[0].reused, "相同输入不再重压缩");
        for path in [&second.groups[0].pak, &second.catalog] {
            assert_eq!(
                fs::metadata(path).unwrap().modified().unwrap(),
                untouched,
                "未变化的 pak/catalog 不应重写"
            );
        }
        assert_eq!(first.groups[0].pak, second.groups[0].pak);
        assert_eq!(original, fs::read(&second.groups[0].pak).unwrap());
        assert_eq!(original_catalog, fs::read(&second.catalog).unwrap());
        let pack = AssetPack::open(&first.groups[0].pak).unwrap();
        assert_eq!(pack.addresses()["hero"], "角色/动画.blob");
        assert_eq!(pack.read("角色/动画.blob").unwrap(), repeated);
        assert_eq!(pack.read("noise.blob").unwrap(), noise);
        assert!(pack.read("empty.blob").unwrap().is_empty());
        assert_eq!(pack.entries()["角色/动画.blob"].compression, compression);
        assert_eq!(
            pack.entries()["noise.blob"].compression,
            Compression::Stored
        );
        assert_eq!(
            pack.read("missing").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
}

#[test]
fn incremental_build_invalidates_content_metadata_and_addresses_only_in_affected_groups() {
    let fixture = Fixture::new();
    fixture.write("data.blob", b"before");
    fixture.write("other.blob", b"unchanged");
    let mut config = xml(r#"
      <group name="main" compression="lz4"><asset address="data" path="data.blob"/></group>
      <group name="other" compression="lz4"><asset path="other.blob"/></group>"#);
    fixture.build(&config);
    let source = fixture.0.join("assets/data.blob");
    let modified = fs::metadata(&source).unwrap().modified().unwrap();
    fixture.write("data.blob", b"after!");
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let report = fixture.build(&config);
    assert_eq!(
        rebuilt_groups(&report),
        ["main"],
        "内容变化即使长度和 mtime 不变也必须重建，其他组应复用"
    );
    assert_eq!(
        AssetCatalog::open(&report.catalog)
            .unwrap()
            .read("data.blob")
            .unwrap(),
        b"after!"
    );

    for metadata in [Some(b"first".as_slice()), Some(b"other".as_slice()), None] {
        if let Some(bytes) = metadata {
            fixture.write("data.blob.meta", bytes);
        } else {
            fs::remove_file(fixture.0.join("assets/data.blob.meta")).unwrap();
        }
        let report = fixture.build(&config);
        assert_eq!(
            rebuilt_groups(&report),
            ["main"],
            ".meta 的新增、修改、删除都参与增量判定"
        );
        let catalog = AssetCatalog::open(&report.catalog).unwrap();
        assert_eq!(catalog.read("data.blob.meta").ok().as_deref(), metadata);
    }

    config.groups[0].assets[0].address = Some("renamed".into());
    let report = fixture.build(&config);
    assert_eq!(rebuilt_groups(&report), ["main"]);
    let catalog = AssetCatalog::open(&report.catalog).unwrap();
    assert!(!catalog.addresses().contains_key("data"));
    assert_eq!(
        catalog.read(&catalog.addresses()["renamed"]).unwrap(),
        b"after!"
    );

    fs::remove_file(source).unwrap();
    assert!(
        build_catalog(
            fixture.0.join("assets"),
            &config,
            fixture.0.join("packs"),
            Platform::Macos
        )
        .is_err(),
        "源文件丢失不能借用旧包掩盖错误"
    );
}

#[test]
fn incremental_build_repairs_missing_or_corrupt_packs_and_discardable_cache() {
    let fixture = Fixture::new();
    fixture.write("data.blob", b"payload");
    fixture.write("other.blob", b"unaffected");
    let config = xml(r#"
      <group name="main" compression="stored"><asset path="data.blob"/></group>
      <group name="other" compression="stored"><asset path="other.blob"/></group>"#);
    let first = fixture.build(&config);
    let pak = &first.groups[0].pak;
    let expected = fs::read(pak).unwrap();
    let original_catalog = fs::read(&first.catalog).unwrap();
    for missing in [true, false] {
        if missing {
            fs::remove_file(pak).unwrap();
        } else {
            let mut damaged = expected.clone();
            // 保持文件长度不变，防止仅检查存在性/大小而错误命中。
            *damaged.last_mut().unwrap() ^= 1;
            fs::write(pak, damaged).unwrap();
        }
        let repaired = fixture.build(&config);
        assert_eq!(rebuilt_groups(&repaired), ["main"]);
        assert_eq!(fs::read(pak).unwrap(), expected);
        assert_eq!(fs::read(&repaired.catalog).unwrap(), original_catalog);
        assert_eq!(
            AssetCatalog::open(&repaired.catalog)
                .unwrap()
                .read("data.blob")
                .unwrap(),
            b"payload"
        );
    }
    let cache = cache_directory(fixture.0.join("packs"))
        .unwrap()
        .join("groups.cache");
    for missing in [true, false] {
        if missing {
            fs::remove_file(&cache).unwrap();
        } else {
            let mut damaged = fs::read(&cache).unwrap();
            *damaged.last_mut().unwrap() ^= 1;
            fs::write(&cache, damaged).unwrap();
        }
        let rebuilt = fixture.build(&config);
        assert!(rebuilt.groups.iter().all(|g| !g.reused));
        assert_eq!(fs::read(pak).unwrap(), expected);
        assert_eq!(fs::read(&rebuilt.catalog).unwrap(), original_catalog);
        assert!(fixture.build(&config).groups.iter().all(|g| g.reused));
    }
}

#[test]
fn damaged_payload_only_fails_when_that_asset_is_requested() {
    let fixture = Fixture::new();
    fixture.write("good.blob", &[9; 4096]);
    fixture.write("bad.blob", &[8; 4096]);
    for compression in [Compression::Stored, Compression::Lz4, Compression::Zstd] {
        let report = fixture.build(&one_group(&["good.blob", "bad.blob"], compression));
        let path = &report.groups[0].pak;
        let pack = AssetPack::open(path).unwrap();
        let mut bytes = fs::read(path).unwrap();
        bytes[pack.entries()["bad.blob"].offset as usize] ^= 0xff;
        fs::write(path, bytes).unwrap();
        let pack = AssetPack::open(path).unwrap();
        assert_eq!(pack.read("good.blob").unwrap(), [9; 4096]);
        assert!(pack.read("bad.blob").is_err());
    }
}

#[test]
fn invalid_headers_indexes_and_truncation_are_rejected() {
    let fixture = Fixture::new();
    fixture.write("data.blob", b"small payload");
    let report = fixture.build(&one_group(&["data.blob"], Compression::Lz4));
    let path = &report.groups[0].pak;
    let original = fs::read(path).unwrap();
    for offset in [0, 7, 8, 16, 24, original.len() - 1] {
        let mut bytes = original.clone();
        bytes[offset] ^= 0xff;
        fs::write(path, bytes).unwrap();
        assert!(AssetPack::open(path).is_err(), "offset {offset}");
    }
    for length in [0, 7, 27, original.len() - 1] {
        fs::write(path, &original[..length]).unwrap();
        assert!(AssetPack::open(path).is_err());
    }
    // 索引 CRC 正确也不能接受越界、巨大分配、目录穿越或失效别名。
    let offset = u64::from_le_bytes(original[8..16].try_into().unwrap()) as usize;
    for (key, value) in [
        ("offset", serde_json::json!(u64::MAX)),
        ("original_size", serde_json::json!(u64::MAX)),
        ("stored_size", serde_json::json!(0)),
    ] {
        let mut index: serde_json::Value = serde_json::from_slice(&original[offset..]).unwrap();
        index["files"]["data.blob"][key] = value;
        write_index(path, &original[..offset], &index);
        assert!(AssetPack::open(path).is_err());
    }
    let mut index: serde_json::Value = serde_json::from_slice(&original[offset..]).unwrap();
    index["files"]["../escape"] = index["files"]["data.blob"].take();
    index["files"].as_object_mut().unwrap().remove("data.blob");
    write_index(path, &original[..offset], &index);
    assert!(AssetPack::open(path).is_err());
}

fn write_index(path: &Path, payload: &[u8], index: &serde_json::Value) {
    let index = serde_json::to_vec(index).unwrap();
    let mut bytes = payload.to_vec();
    bytes[16..24].copy_from_slice(&(index.len() as u64).to_le_bytes());
    bytes[24..28].copy_from_slice(&crc32fast::hash(&index).to_le_bytes());
    bytes.extend(index);
    fs::write(path, bytes).unwrap();
}

#[test]
fn invalid_build_preserves_previous_catalog_and_packs_and_rejects_recursive_output() {
    let fixture = Fixture::new();
    fixture.write("data.blob", b"keep me");
    let report = fixture.build(&one_group(&["data.blob"], Compression::Lz4));
    let original = fs::read(&report.groups[0].pak).unwrap();
    let original_catalog = fs::read(&report.catalog).unwrap();
    for (address, target) in [("hero", "absent"), ("../hero", "data.blob")] {
        let mut config = one_group(&[target], Compression::Lz4);
        config.groups[0].assets[0].address = Some(address.into());
        assert!(
            build_catalog(
                fixture.0.join("assets"),
                &config,
                fixture.0.join("packs"),
                Platform::Macos
            )
            .is_err()
        );
        assert_eq!(fs::read(&report.groups[0].pak).unwrap(), original);
        assert_eq!(fs::read(&report.catalog).unwrap(), original_catalog);
    }
    assert!(
        build_catalog(
            fixture.0.join("assets"),
            &one_group(&["data.blob"], Compression::Lz4),
            fixture.0.join("assets/recursive"),
            Platform::Macos,
        )
        .is_err()
    );
    assert_eq!(
        fs::read_dir(fixture.0.join("packs")).unwrap().count(),
        2,
        "失败不能残留临时包"
    );
}

#[cfg(unix)]
#[test]
fn source_symlinks_are_rejected() {
    let fixture = Fixture::new();
    std::os::unix::fs::symlink("..", fixture.0.join("assets/loop")).unwrap();
    assert!(
        build_catalog(
            fixture.0.join("assets"),
            &one_group(&["loop/file.blob"], Compression::Lz4),
            fixture.0.join("bad"),
            Platform::Macos,
        )
        .is_err()
    );
}

#[test]
fn pack_rejects_retired_signatures_and_unknown_versions() {
    let fixture = Fixture::new();
    fixture.write("data.bin", b"payload");
    let config = xml(r#"<group name="data" compression="stored"><asset path="data.bin"/></group>"#);
    let first = fixture.build(&config);
    let path = &first.groups[0].pak;
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[..8], b"PIPPAK01");
    assert_eq!(
        AssetPack::open(path).unwrap().read("data.bin").unwrap(),
        b"payload"
    );
    let mut bytes = bytes;
    for magic in [b"OLDPAK02", b"PPTPAK02", b"PIPPAK02"] {
        bytes[..8].copy_from_slice(magic);
        fs::write(path, &bytes).unwrap();
        assert!(AssetPack::open(path).is_err());
    }
}

#[test]
fn catalogs_and_packages_are_reproduced_byte_for_byte() {
    for (name, xml) in [
        (
            "handles",
            r#"<addressables version="1"><group name="characters" compression="zstd">
      <asset address="hero" path="角色/parent.blob"/>
      <asset address="hero-alias" path="角色/parent.blob"/>
    </group>
    <group name="children" compression="lz4"><asset path="角色/child.blob"/></group>
    <group name="sidecars" compression="stored"><asset path="角色/sidecar.txt"/></group></addressables>"#,
        ),
        (
            "reader",
            r#"<addressables version="1"><group name="first" compression="zstd"><asset path="角色/a.blob"/></group>
    <group name="second" compression="lz4"><asset path="角色/b.blob"/></group></addressables>"#,
        ),
        (
            "missing",
            r#"<addressables version="1"><group name="good" compression="zstd"><asset address="good" path="good.blob"/></group>
    <group name="missing" compression="lz4"><asset address="missing" path="missing.blob"/></group></addressables>"#,
        ),
        (
            "empty",
            r#"<addressables version="1"><group name="mobile" compression="zstd"><asset address="touch" path="mobile.blob" platforms="android,ios"/></group></addressables>"#,
        ),
    ] {
        let scenario = support::golden::SCENARIOS
            .iter()
            .find(|scenario| scenario.name == name)
            .unwrap();
        let fixture = Fixture::new();
        for (path, bytes) in scenario.sources {
            fixture.write(path, bytes);
        }
        let report = fixture.build(&BuildConfig::from_xml(xml).unwrap());
        assert_eq!(
            fs::read(&report.catalog).unwrap(),
            scenario.catalog.as_bytes(),
            "{} 的目录格式和内容哈希名称保持一致",
            scenario.name,
        );
        assert_eq!(report.groups.len(), scenario.packs.len());
        for (name, bytes) in scenario.packs {
            assert_eq!(
                fs::read(fixture.0.join("packs").join(name)).unwrap(),
                *bytes,
                "{} / {name} 的包字节保持一致",
                scenario.name,
            );
        }
    }
}
