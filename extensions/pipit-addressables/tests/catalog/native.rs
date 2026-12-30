use super::{ATLAS, Fixture, catalog_file, pack, pack_with_size};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use pipit_addressables::{NativeAddressables, native_geometry::URect, pack::Compression};
use std::{
    fs,
    io::{Cursor, ErrorKind},
    sync::Arc,
    thread,
};

fn open(fixture: &Fixture, xml: &str) -> NativeAddressables {
    NativeAddressables::open(catalog_file(fixture, xml)).unwrap()
}

fn picture(format: ImageFormat) -> Vec<u8> {
    let rgb = RgbImage::from_fn(4, 2, |x, _| Rgb([if x < 2 { 0 } else { 250 }, 70, 42]));
    let mut data = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(rgb)
        .write_to(&mut data, format)
        .unwrap();
    data.into_inner()
}

#[test]
fn compressed_aliases_share_bytes_across_threads_and_survive_eviction() {
    let raw = [37; 4096];
    for codec in [Compression::Lz4, Compression::Zstd] {
        let fixture = Fixture::new();
        let store = open(&fixture, ATLAS);
        assert_eq!(store.read("left").unwrap_err().kind(), ErrorKind::NotFound);
        fixture.write("ui.pack", &pack(&raw, codec));
        let other = store.clone();
        let worker = thread::spawn(move || other.read("right").unwrap());
        let first = store.read("left").unwrap();
        assert!(Arc::ptr_eq(&first, &worker.join().unwrap()));
        assert!(Arc::ptr_eq(&first, &store.read_file("page.png").unwrap()));
        fs::remove_file(store.catalog().group_pack_path("ui").unwrap()).unwrap();
        assert!(Arc::ptr_eq(&first, &store.read("right").unwrap()));
        store.clear_cache();
        assert!(store.read("left").is_err());
        assert_eq!(&*first, &raw);
        for key in ["../page.png", "other", "C:/page.png"] {
            assert_eq!(
                store.read_file(key).unwrap_err().kind(),
                ErrorKind::NotFound
            );
            assert!(store.read(key).is_err());
        }
    }
}

#[test]
fn valid_index_crc_does_not_authorize_a_false_output_size() {
    let fixture = Fixture::new();
    for codec in [Compression::Lz4, Compression::Zstd] {
        for declared in [1024, 8192, usize::MAX] {
            fixture.write("ui.pack", &pack_with_size(&[5; 4096], codec, declared));
            let error = open(&fixture, ATLAS).read("left").unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidData, "{codec:?} {declared}");
        }
    }
}

#[test]
fn png_regions_share_a_page_and_do_not_copy_pixels() {
    let fixture = Fixture::new();
    let png = picture(ImageFormat::Png);
    fixture.write("ui.pack", &pack(&png, Compression::Stored));
    let store = open(&fixture, ATLAS);
    let right = store.image("right").unwrap();
    let left = store.clone().image("left").unwrap();
    assert!(Arc::ptr_eq(&right.page, &left.page));
    assert_eq!(right.rect, URect::new(2, 0, 4, 2));
    assert_eq!(left.rect.max.x, right.rect.min.x);
    assert_eq!(right.page.get_pixel(2, 0), Some(&[250, 70, 42, 255]));
    assert_eq!(left.page.get_pixel(0, 1), Some(&[0, 70, 42, 255]));
    assert_eq!(&*store.read("left").unwrap(), png);
    store.clear_cache();
    assert!(!Arc::ptr_eq(&left.page, &store.image("left").unwrap().page));
}

#[test]
fn one_shot_reads_bypass_both_slots_and_transfer_the_original_allocation() {
    let fixture = Fixture::new();
    let png = picture(ImageFormat::Png);
    fixture.write("ui.pack", &pack(&png, Compression::Stored));
    let store = open(&fixture, ATLAS);
    assert_eq!(store.read_uncached("left").unwrap(), png);
    assert_eq!(store.read_file_uncached("page.png").unwrap(), png);
    assert!(store.read_file_uncached("../page.png").is_err());
    let other = store.clone();
    let page = thread::spawn(move || other.image_uncached("right").unwrap())
        .join()
        .unwrap();
    assert_eq!(page.dimensions(), (4, 2));
    let ptr = page.as_raw().as_ptr();
    let pixels = page.into_raw();
    assert_eq!(ptr, pixels.as_ptr());
    assert!(!store.evict_file("page.png"));

    let cached = store.image("left").unwrap();
    let bytes = store.read("left").unwrap();
    fs::remove_file(store.catalog().group_pack_path("ui").unwrap()).unwrap();
    assert!(store.read_uncached("right").is_err());
    assert!(store.image_uncached("right").is_err());
    assert!(Arc::ptr_eq(
        &cached.page,
        &store.image("right").unwrap().page
    ));
    assert!(store.clone().evict_file("page.png"));
    assert!(store.read("left").is_err());
    assert!(store.image("right").is_err());
    assert_eq!(cached.page.as_raw(), pixels);
    assert_eq!(&*bytes, png);
}

#[test]
fn evicting_a_physical_file_preserves_other_cached_files() {
    let fixture = Fixture::new();
    let store = scenario(&fixture, "handles");
    let hero = store.read("hero").unwrap();
    let side = store.read_file("角色/sidecar.txt").unwrap();
    assert!(store.evict_file(store.catalog().resolve("hero-alias").unwrap()));
    assert!(!Arc::ptr_eq(&hero, &store.read("hero").unwrap()));
    assert!(Arc::ptr_eq(
        &side,
        &store.read_file("角色/sidecar.txt").unwrap()
    ));
}

#[test]
fn ordinary_jpeg_uses_full_extent_and_opaque_rgba() {
    let fixture = Fixture::new();
    let xml = ATLAS
        .lines()
        .filter(|line| !line.contains("<sprite") && !line.contains("<page"))
        .collect::<String>();
    fixture.write(
        "ui.pack",
        &pack(&picture(ImageFormat::Jpeg), Compression::Stored),
    );
    let store = open(&fixture, &xml);
    assert!(store.catalog().sprite("left").unwrap().is_none());
    let image = store.image("left").unwrap();
    assert_eq!(image.rect, URect::new(0, 0, 4, 2));
    assert_eq!(image.page.as_raw().len(), 32);
    assert!(image.page.pixels().iter().all(|pixel| pixel[3] == 255));
}

#[test]
fn invalid_images_and_page_size_mismatches_fail_without_losing_valid_bytes() {
    let fixture = Fixture::new();
    let png = picture(ImageFormat::Png);
    for bytes in [b"not an image".as_slice(), &png[..16], &png] {
        fixture.write("ui.pack", &pack(bytes, Compression::Stored));
        let store = open(&fixture, &ATLAS.replace("width=\"4\"", "width=\"5\""));
        assert_eq!(
            store.image("left").unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(
            store.image_uncached("left").unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(&*store.read("left").unwrap(), bytes);
    }
}

#[test]
fn bad_index_truncation_and_payload_crc_are_not_cached_as_successes() {
    let fixture = Fixture::new();
    let store = open(&fixture, ATLAS);
    let valid = pack(b"verified", Compression::Stored);
    for len in [0, 27, valid.len() - 1] {
        fixture.write("ui.pack", &valid[..len]);
        assert!(store.read("left").is_err());
    }
    for offset in [0, 24, valid.len() - 1, 28] {
        let mut damaged = valid.clone();
        damaged[offset] ^= 1;
        fixture.write("ui.pack", &damaged);
        assert_eq!(
            store.read("left").unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }
    // 索引已通过校验，但包随后被截短，不能只读取仍完整的载荷。
    fixture.write("ui.pack", &valid[..valid.len() - 1]);
    assert!(store.read("right").is_err());
    fixture.write("ui.pack", &valid);
    assert_eq!(&*store.read("left").unwrap(), b"verified");
}

#[cfg(unix)]
#[test]
fn symlink_escape_is_blocked_before_and_after_index_load() {
    let fixture = Fixture::new();
    let store = open(&fixture, ATLAS);
    let outside = fixture.0.join("outside.pack");
    let inside = store.catalog().group_pack_path("ui").unwrap();
    fs::write(&outside, pack(b"data", Compression::Stored)).unwrap();
    for _ in 0..2 {
        std::os::unix::fs::symlink(&outside, inside).unwrap();
        assert!(store.read("right").is_err());
        fs::remove_file(inside).unwrap();
        fs::copy(&outside, inside).unwrap();
        assert_eq!(&*store.read("left").unwrap(), b"data");
        store.clear_cache();
        fs::remove_file(inside).unwrap();
    }
}

fn scenario(fixture: &Fixture, name: &str) -> NativeAddressables {
    let case = super::support::golden::SCENARIOS
        .iter()
        .find(|s| s.name == name)
        .unwrap();
    for (pack, data) in case.packs {
        fixture.write(pack, data);
    }
    open(fixture, case.catalog)
}

#[test]
fn aliases_share_a_file_and_cross_pack_data_lives_until_the_last_pin() {
    use pipit_addressables::store::AssetStore;
    let fixture = Fixture::new();
    let assets = scenario(&fixture, "handles");
    let catalog = assets.catalog();
    let files = catalog.files();
    assert_eq!(catalog.group_names().count(), 3);
    assert_eq!(files.values().filter(|g| *g == "characters").count(), 1);
    assert_eq!(files["角色/sidecar.txt"], "sidecars");
    assert_eq!(files["角色/child.blob"], "children");
    assert!(catalog.group_pack_path("unknown").is_err());
    let parent = assets.read("hero").unwrap();
    let alias = assets.read("hero-alias").unwrap();
    assert!(Arc::ptr_eq(&parent, &alias));
    let path = catalog.resolve("hero").unwrap();
    let (dir, _) = path.rsplit_once('/').unwrap();
    let sibling = |file| assets.read_file(&format!("{dir}/{file}")).unwrap();
    let sidecar = sibling("sidecar.txt");
    let child = sibling("child.blob");
    assert_eq!([&*parent, &*sidecar].concat(), b"parent+sidecar");
    assert_eq!(&*child, b"child");
    let weak = [&parent, &sidecar, &child].map(Arc::downgrade);
    let mut store = AssetStore::new();
    let id = store
        .insert_with_address(path, [parent, sidecar, child])
        .unwrap();
    let alias_id = store
        .by_address(catalog.resolve("hero-alias").unwrap())
        .unwrap();
    assert_eq!(id, alias_id);
    let group = store.handle(id).unwrap();
    let pin = store.handle(alias_id).unwrap();
    drop(alias);
    assets.clear_cache();
    assert_eq!(store.handle_count(id), Some(2));
    drop(pin);
    assert!(store.remove(id).is_none());
    assert!(weak.iter().all(|v| v.upgrade().is_some()));
    drop(group);
    assert!(store.remove(id).is_some());
    assert!(weak.iter().all(|v| v.upgrade().is_none()));
}

#[test]
fn parallel_pack_reads_have_independent_seekable_payloads_and_exact_metadata() {
    use std::io::{Read, Seek, SeekFrom};
    let fixture = Fixture::new();
    let assets = scenario(&fixture, "reader");
    let source = assets.clone();
    let a = thread::spawn(move || {
        let mut cursor = Cursor::new(source.read_file("角色/a.blob").unwrap());
        cursor.seek(SeekFrom::Start(4000)).unwrap();
        let mut tail = vec![];
        cursor.read_to_end(&mut tail).unwrap();
        tail
    });
    assert_eq!(&*assets.read_file("角色/b.blob").unwrap(), &[2; 4096]);
    assert_eq!(a.join().unwrap(), [1; 96]);
    assert_eq!(&*assets.read_file("角色/a.blob.meta").unwrap(), b"metadata");
    for bad in ["角色/b.blob.meta", r"角色\a.blob", "角色//a.blob"] {
        assert_eq!(
            assets.read_file(bad).unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }
}

#[test]
fn restoring_missing_group_retries_without_evicting_other_groups() {
    let fixture = Fixture::new();
    let assets = scenario(&fixture, "missing");
    let pack = |name| assets.catalog().group_pack_path(name).unwrap();
    let path = pack("missing");
    let bytes = fs::read(path).unwrap();
    fs::remove_file(path).unwrap();
    let good = assets.read("good").unwrap();
    assert_eq!(&*good, b"good");
    assert_eq!(
        assets.read("missing").unwrap_err().kind(),
        ErrorKind::NotFound
    );
    fs::copy(pack("good"), path).unwrap();
    assert_eq!(
        assets.read("missing").unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    fs::write(path, bytes).unwrap();
    assert_eq!(&*assets.read("missing").unwrap(), b"missing");
    assert!(Arc::ptr_eq(&good, &assets.read("good").unwrap()));
}

#[test]
fn empty_native_catalog_requires_no_packs() {
    let fixture = Fixture::new();
    let assets = scenario(&fixture, "empty");
    let catalog = assets.catalog();
    assert_eq!(
        catalog.platform(),
        pipit_addressables::config::Platform::Macos
    );
    assert!(catalog.files().is_empty() && catalog.group_names().next().is_none());
    assert_eq!(
        assets.read("absent").unwrap_err().kind(),
        ErrorKind::NotFound
    );
}
