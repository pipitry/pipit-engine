//! 默认核心也要实际读取固定包，不能靠离线构建器或宿主插件完成验证。

#[cfg(feature = "native-runtime")]
#[path = "catalog/native.rs"]
mod native;
mod support;

use pipit_addressables::{
    FsSource, NativeAddressables,
    catalog::AssetCatalog,
    geometry::UVec2,
    pack::{AssetPack, Compression},
};
use std::{fs, io, path::PathBuf};
use support::Fixture;

fn catalog_file(fixture: &Fixture, xml: &str) -> PathBuf {
    fixture.write("catalog.xml", xml.as_bytes());
    fixture.0.join("assets/catalog.xml")
}

#[test]
fn published_fixtures_are_readable_without_the_builder() {
    for case in support::golden::SCENARIOS {
        let fixture = Fixture::new();
        let catalog = AssetCatalog::open(catalog_file(&fixture, case.catalog)).unwrap();
        assert_eq!(
            catalog.group_names().count(),
            case.packs.len(),
            "{}",
            case.name
        );
        for (name, bytes) in case.packs {
            fixture.write(name, bytes);
        }
        for (path, expected) in case.sources {
            let result = catalog.read(path);
            if case.name == "empty" {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotFound);
            } else {
                assert_eq!(result.unwrap(), *expected);
            }
        }
    }
}

const ATLAS: &str = r#"<catalog version="1" platform="linux">
    <group name="ui" pak="ui.pack">
        <page path="page.png" width="4" height="2"/>
        <sprite address="left" page="page.png" x="0" y="0" width="2" height="2"/>
        <sprite address="right" page="page.png" x="2" y="0" width="2" height="2"/>
        <asset path="page.png" address="left"/>
        <asset path="page.png" address="right"/>
    </group>
</catalog>"#;

#[test]
fn regions_and_logical_keys_do_not_require_pack_io() {
    let fixture = Fixture::new();
    let catalog = AssetCatalog::open(catalog_file(&fixture, ATLAS)).unwrap();
    assert_eq!(catalog.resolve("right").unwrap(), "page.png");
    let (page, sprite) = catalog.sprite("right").unwrap().unwrap();
    assert_eq!(page.size, UVec2::new(4, 2));
    assert_eq!(sprite.rect.size(), UVec2::splat(2));
    assert_eq!(sprite.rect.as_rect().max, page.size.as_vec2());
    assert_eq!(sprite.rect.min.x, 2);
    assert_eq!(
        catalog.sprite("missing").unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert!(!fs::exists(catalog.group_pack_path("ui").unwrap()).unwrap());
}

#[test]
fn malformed_routes_and_regions_are_rejected_before_reading() {
    let fixture = Fixture::new();
    for xml in [
        ATLAS.replace("ui.pack", "../ui.pack"),
        ATLAS.replace("ui.pack", "sub/ui.pack"),
        ATLAS.replace("page.png", "/root.png"),
        ATLAS.replace("page.png", "..\\escape"),
        ATLAS.replace("left", "../../left"),
        ATLAS.replace("left", "right"),
        ATLAS.replace("page=\"page.png\"", "page=\"missing\""),
        ATLAS.replace("x=\"2\"", "x=\"3\""),
        ATLAS.replace("height=\"2\"", "height=\"0\""),
        ATLAS
            .replace("width=\"4\"", "width=\"4294967295\"")
            .replace("x=\"2\"", "x=\"4294967295\""),
    ] {
        assert!(
            AssetCatalog::open(catalog_file(&fixture, &xml)).is_err(),
            "{xml}"
        );
    }
}

#[test]
fn native_decoder_uses_resolved_extension_and_caches_success_only() {
    use pipit_addressables::{
        decoder::{DecodedAsset, DecoderRegistry},
        store::AssetStore,
    };
    let case = &support::golden::SCENARIOS[0];
    let fixture = Fixture::new();
    let source = NativeAddressables::open(catalog_file(&fixture, case.catalog)).unwrap();
    let mut decoders = DecoderRegistry::new();
    decoders.register("blob", |bytes: &[u8]| {
        Ok(DecodedAsset {
            value: bytes.to_vec(),
            dependencies: vec!["part".into()],
        })
    });
    let mut store = AssetStore::new();
    let address = source.catalog().addresses().keys().next().unwrap();
    assert!(decoders.load(&source, &mut store, address).is_err());
    let (name, data) = case.packs[0];
    fixture.write(name, data);
    let id = decoders.load(&source, &mut store, address).unwrap();
    assert_eq!(store.get(id).unwrap(), case.sources[0].1);
    assert_eq!(store.dependencies(id).unwrap(), &["part"]);
    source.clear_cache();
    fs::remove_file(fixture.0.join("assets").join(name)).unwrap();
    assert_eq!(decoders.load(&source, &mut store, address).unwrap(), id);
    assert_eq!(store.revision(), 1);
}

// 不启用 build；从格式契约独立构造单文件包，以便分开破坏头、索引和载荷。
fn pack(raw: &[u8], compression: Compression) -> Vec<u8> {
    pack_with_size(raw, compression, raw.len())
}

fn pack_with_size(raw: &[u8], compression: Compression, declared: usize) -> Vec<u8> {
    let stored = match compression {
        Compression::Stored => raw.to_vec(),
        Compression::Lz4 => lz4_flex::block::compress(raw),
        Compression::Zstd => zstd::bulk::compress(raw, 1).unwrap(),
    };
    let index = serde_json::to_vec(&serde_json::json!({
        "addresses": {"left": "page.png", "right": "page.png"},
        "files": {"page.png": {
            "offset": 28, "stored_size": stored.len(), "original_size": declared,
            "compression": compression, "checksum": crc32fast::hash(raw)
        }}
    }))
    .unwrap();
    let mut bytes = b"PIPPAK01".to_vec();
    bytes.extend((28 + stored.len() as u64).to_le_bytes());
    bytes.extend((index.len() as u64).to_le_bytes());
    bytes.extend(crc32fast::hash(&index).to_le_bytes());
    bytes.extend(stored);
    bytes.extend(index);
    bytes
}

#[test]
fn lazy_pack_is_bound_to_the_original_release() {
    const OTHER: &str = "PIPIT_TEST_OTHER_RELEASE";
    if let Some(other) = std::env::var_os(OTHER) {
        let source = FsSource::new(".").unwrap();
        let first = NativeAddressables::open_with_source(source.clone(), "catalog.xml").unwrap();
        let standalone = AssetPack::open_with_source(source, "ui.pack").unwrap();
        std::env::set_current_dir(other).unwrap();
        let second =
            NativeAddressables::open_with_source(FsSource::new(".").unwrap(), "catalog.xml")
                .unwrap();
        assert_eq!(&*second.read("left").unwrap(), b"other");
        assert_eq!(&*first.read("left").unwrap(), b"first");
        assert_eq!(standalone.read("page.png").unwrap(), b"first");
        return;
    }

    // 仅子进程切换工作目录。两份只读发布的文件名、地址相同，载荷和索引 CRC 各自有效。
    let root = support::TempDir::new();
    let mut restore = Vec::new();
    for name in ["first", "other"] {
        let dir = root.join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("catalog.xml"), ATLAS).unwrap();
        fs::write(
            dir.join("ui.pack"),
            pack(name.as_bytes(), Compression::Stored),
        )
        .unwrap();
        for path in [dir.join("catalog.xml"), dir.join("ui.pack"), dir] {
            let mut permissions = path.metadata().unwrap().permissions();
            restore.push((path.clone(), permissions.clone()));
            permissions.set_readonly(true);
            fs::set_permissions(path, permissions).unwrap();
        }
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "lazy_pack_is_bound_to_the_original_release",
            "--nocapture",
        ])
        .env(OTHER, root.join("other"))
        .current_dir(root.join("first"))
        .output()
        .unwrap();
    for (path, permissions) in restore.into_iter().rev() {
        fs::set_permissions(path, permissions).unwrap();
    }
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}

#[cfg(unix)]
#[test]
fn injected_source_rejects_intermediate_symlinks() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let root = fixture.0.join("assets");
    let source = FsSource::new(&root).unwrap();
    fixture.write("nested/catalog.xml", ATLAS.as_bytes());
    fixture.write("nested/ui.pack", &pack(b"outside", Compression::Stored));
    let catalog = AssetCatalog::open_with_source(source.clone(), "nested/catalog.xml").unwrap();
    let standalone = AssetPack::open_with_source(source.clone(), "nested/ui.pack").unwrap();
    let outside = fixture.0.join("outside");
    fs::rename(root.join("nested"), &outside).unwrap();
    symlink(&outside, root.join("nested")).unwrap();
    let reopened = AssetCatalog::open_with_source(source.clone(), "nested/catalog.xml");
    assert_eq!(reopened.err().unwrap().kind(), io::ErrorKind::InvalidData);
    let pack = AssetPack::open_with_source(source.clone(), "nested/ui.pack");
    assert_eq!(pack.err().unwrap().kind(), io::ErrorKind::InvalidData);
    assert_eq!(
        catalog.read("page.png").unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        standalone.read("page.png").unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );

    symlink(outside.join("ui.pack"), root.join("ui.pack")).unwrap();
    let leaf = AssetPack::open_with_source(source, "ui.pack");
    assert_eq!(leaf.err().unwrap().kind(), io::ErrorKind::InvalidData);
    let legacy = AssetPack::open(root.join("ui.pack"));
    assert_eq!(legacy.err().unwrap().kind(), io::ErrorKind::InvalidData);
}
