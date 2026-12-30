//! Simulate Stored assets in a read-only container. No filesystem or builder.
use pipit_addressables::{
    AssetReadSource, DynSource, NativeAddressables, PackSource,
    catalog::AssetCatalog,
    config::Platform,
    pack::{AssetPack, MAX_ASSET_SIZE},
};
#[path = "source/fixture.rs"]
mod fixture;
use fixture::{BASIS, INDEX, PNG, SECOND, stored_pack};
use std::{
    io::{self, ErrorKind, Read, Seek, SeekFrom},
    path::Path,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

const XML: &str = r#"<catalog version="1" platform="android">
    <group name="pages" pak="pages.pak">
        <asset path="page/pixel.png" address="pixel"/>
        <asset path="page/pixel.basis" address="texture"/>
    </group>
</catalog>"#;
const CATALOG: &str = "asset-packs/catalog.xml";
const PAK: &str = "asset-packs/pages.pak";
const HEADER: u64 = 28;

#[derive(Default)]
struct Trace {
    opened: Mutex<Vec<String>>,
    // (cursor id, logical offset, actual bytes returned), excluding XML.
    reads: Mutex<Vec<(usize, u64, usize)>>,
    trim: AtomicUsize,
    eof_at: AtomicUsize,
    both: Condvar,
}

#[derive(Clone, Copy, Default)]
enum CursorMode {
    #[default]
    Normal,
    WrongPosition,
    ShortReads,
}

// Deliberately not Clone: cursors borrow the container, never copy its bytes.
struct Container {
    xml: String,
    pak: Option<Vec<u8>>,
    gap: u64,
    trace: Arc<Trace>,
    parallel: bool,
    mode: CursorMode,
}

impl Container {
    fn new(padding: u64) -> Self {
        Self {
            xml: XML.into(),
            pak: Some(stored_pack(padding, &[])),
            gap: padding * MAX_ASSET_SIZE,
            trace: Arc::default(),
            parallel: false,
            mode: CursorMode::Normal,
        }
    }

    fn edit_index(&mut self, edit: impl FnOnce(&mut serde_json::Value)) {
        let bytes = self.pak.as_mut().unwrap();
        let mut index = serde_json::from_slice(&bytes[INDEX as usize..]).unwrap();
        edit(&mut index);
        let index = serde_json::to_vec(&index).unwrap();
        bytes[16..24].copy_from_slice(&(index.len() as u64).to_le_bytes());
        bytes[24..28].copy_from_slice(&crc32fast::hash(&index).to_le_bytes());
        bytes.truncate(INDEX as usize);
        bytes.extend(index);
    }
}

impl AssetReadSource for Container {
    fn open(&self, path: &Path) -> io::Result<impl Read + Seek> {
        let key = path.to_str().unwrap();
        let id = {
            let mut opened = self.trace.opened.lock().unwrap();
            opened.push(key.to_owned());
            opened.len()
        };
        let (bytes, gap, trace) = match key {
            CATALOG | "catalog.xml" => (self.xml.as_bytes(), 0, None),
            PAK | "pages.pak" => {
                let bytes = self.pak.as_deref().ok_or(ErrorKind::NotFound)?;
                let len = bytes.len() - self.trace.trim.load(Ordering::Relaxed);
                (&bytes[..len], self.gap, Some(&*self.trace))
            }
            _ => return Err(ErrorKind::NotFound.into()),
        };
        Ok(View {
            id,
            bytes,
            gap,
            pos: 0,
            trace,
            parallel: self.parallel,
            mode: self.mode,
        })
    }
}

struct View<'a> {
    id: usize,
    bytes: &'a [u8],
    gap: u64,
    pos: u64,
    trace: Option<&'a Trace>,
    parallel: bool,
    mode: CursorMode,
}

impl Seek for View<'_> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let end = self.bytes.len() as u64 + self.gap;
        self.pos = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => end.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        }
        .ok_or(ErrorKind::InvalidInput)?;
        // Only misreport the position: the following bytes would still have a valid CRC.
        if matches!(self.mode, CursorMode::WrongPosition) && from == SeekFrom::Start(HEADER) {
            return Ok(self.pos + 1);
        }
        Ok(self.pos)
    }
}

impl Read for View<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let offset = if self.pos < HEADER {
            self.pos
        } else {
            assert!(self.pos >= HEADER + self.gap, "read into sparse padding");
            self.pos - self.gap
        };
        let start = usize::try_from(offset).unwrap();
        let mut limit = buf.len();
        if matches!(self.mode, CursorMode::ShortReads) {
            limit = limit.min(3);
        }
        if let Some(trace) = self.trace
            && (HEADER..INDEX).contains(&offset)
        {
            let eof = trace.eof_at.load(Ordering::Relaxed);
            if eof != 0 {
                limit = limit.min(eof.saturating_sub(start));
            }
        }
        let n = self
            .bytes
            .get(start..)
            .unwrap_or_default()
            .read(&mut buf[..limit])?;
        if let Some(trace) = self.trace {
            let mut reads = trace.reads.lock().unwrap();
            reads.push((self.id, self.pos, n));
            if self.parallel && (HEADER..INDEX).contains(&offset) {
                // Both payload cursors must be live together; fail rather than hang on a shared lock.
                trace.both.notify_all();
                let (_reads, timeout) = trace
                    .both
                    .wait_timeout_while(reads, Duration::from_secs(5), |r| {
                        r.iter()
                            .filter(|(_, at, _)| (HEADER..INDEX).contains(at))
                            .count()
                            < 2
                    })
                    .unwrap();
                assert!(!timeout.timed_out(), "serialized payload reads");
            }
        }
        self.pos += n as u64;
        Ok(n)
    }
}

#[test]
fn relative_catalog_is_lazy_and_native_handles_share_only_requested_bytes() {
    let source = Container::new(0);
    let trace = source.trace.clone();
    let index_len = source.pak.as_ref().unwrap().len() - INDEX as usize;
    let catalog = AssetCatalog::open_with_source(source, CATALOG).unwrap();
    assert_eq!(catalog.platform(), Platform::Android);
    assert_eq!(catalog.group_pack_path("pages").unwrap(), Path::new(PAK));
    assert_eq!(*trace.opened.lock().unwrap(), [CATALOG]);
    let assets = NativeAddressables::from_catalog(catalog);
    let pixel = assets.read("pixel").unwrap();
    assert_eq!(&*pixel, PNG);
    assert!(Arc::ptr_eq(
        &pixel,
        &assets.clone().read_file("page/pixel.png").unwrap()
    ));
    #[cfg(feature = "native-runtime")]
    assert_eq!(assets.image("pixel").unwrap().page.as_raw(), [0, 0, 0, 255]);
    assert_eq!(*trace.opened.lock().unwrap(), [CATALOG, PAK, PAK]);
    assert_eq!(
        *trace.reads.lock().unwrap(),
        [
            (2, 0, HEADER as usize),
            (2, INDEX, index_len),
            (3, HEADER, PNG.len())
        ]
    );
    assets.clear_cache();
    assert_eq!(&*assets.read("texture").unwrap(), BASIS);
    assert_eq!(trace.reads.lock().unwrap()[3..], [(4, SECOND, BASIS.len())]);
}

#[test]
fn offsets_beyond_four_gib_do_not_copy_intervening_entries() {
    check_sparse(std::convert::identity);
}

fn check_sparse<S: PackSource>(wrap: impl FnOnce(Container) -> S) {
    let source = Container::new(8);
    let trace = source.trace.clone();
    let index_len = source.pak.as_ref().unwrap().len() - INDEX as usize;
    let pack = AssetPack::open_with_source(wrap(source), PAK).unwrap();
    let gap = 1_u64 << 32;
    assert_eq!(pack.entries()["page/pixel.basis"].offset, gap + SECOND);
    assert_eq!(pack.read("page/pixel.basis").unwrap(), BASIS);
    assert_eq!(
        *trace.reads.lock().unwrap(),
        [
            (1, 0, HEADER as usize),
            (1, gap + INDEX, index_len),
            (2, gap + SECOND, BASIS.len())
        ]
    );
}

#[test]
fn concurrent_entries_have_distinct_cursors_and_one_index() {
    check_concurrent(std::convert::identity);
}

#[test]
fn erased_borrowing_cursors_support_parallel_and_sparse_ranges() {
    check_sparse(DynSource::new);
    check_concurrent(DynSource::new);
}

fn check_concurrent<S: PackSource + Send + Sync + 'static>(wrap: impl FnOnce(Container) -> S) {
    let mut source = Container::new(0);
    source.parallel = true;
    let trace = source.trace.clone();
    let assets = NativeAddressables::open_with_source(wrap(source), "catalog.xml").unwrap();
    let other = assets.clone();
    let worker = thread::spawn(move || other.read("texture").unwrap());
    assert_eq!(&*assets.read("pixel").unwrap(), PNG);
    assert_eq!(&*worker.join().unwrap(), BASIS);
    assert_eq!(
        *trace.opened.lock().unwrap(),
        ["catalog.xml", "pages.pak", "pages.pak", "pages.pak"]
    );
    let reads = trace.reads.lock().unwrap();
    assert_eq!(reads.len(), 4);
    assert_eq!((reads[0].0, reads[1].0), (2, 2));
    assert_ne!(reads[2].0, reads[3].0);
    let mut payloads = [reads[2].1, reads[3].1];
    payloads.sort();
    assert_eq!(payloads, [HEADER, SECOND]);
}

#[test]
fn invalid_keys_are_rejected_before_open_and_missing_files_stay_missing() {
    for key in [
        "", ".", "..", "a/../x", "a/./x", "/x", "a//x", "a/", "a\0b", "a\\b", "C:/x", "a/#x",
    ] {
        let source = Container::new(0);
        let trace = source.trace.clone();
        assert!(AssetCatalog::open_with_source(source, key).is_err());
        assert!(trace.opened.lock().unwrap().is_empty());
        let source = Container::new(0);
        let trace = source.trace.clone();
        assert!(AssetPack::open_with_source(source, key).is_err());
        assert!(trace.opened.lock().unwrap().is_empty());
    }
    for name in [
        "",
        "../x.pak",
        "..\\x.pak",
        "/x.pak",
        "dir/x.pak",
        "a\0.pak",
        "C:/x.pak",
    ] {
        let mut source = Container::new(0);
        source.xml = XML.replace("pages.pak", name);
        assert!(
            AssetCatalog::open_with_source(source, CATALOG).is_err(),
            "{name:?}"
        );
    }
    let missing = AssetCatalog::open_with_source(Container::new(0), "missing.xml");
    assert_eq!(missing.err().unwrap().kind(), ErrorKind::NotFound);
    let mut source = Container::new(0);
    source.pak = None;
    let trace = source.trace.clone();
    let assets = NativeAddressables::open_with_source(source, CATALOG).unwrap();
    for key in [
        "",
        "../pixel",
        "/pixel",
        "page\\pixel.png",
        "pixel\0",
        "missing",
    ] {
        assert_eq!(assets.read(key).unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(
            assets.read_file(key).unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }
    assert_eq!(*trace.opened.lock().unwrap(), [CATALOG]);
    assert_eq!(
        assets.read("pixel").unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(*trace.opened.lock().unwrap(), [CATALOG, PAK]);
}

#[test]
fn corrupt_header_index_and_payload_fail_before_caching() {
    for (at, bytes) in [
        (0, [0; 8]),
        (8, (HEADER - 1).to_le_bytes()),
        (8, u64::MAX.to_le_bytes()),
        (16, u64::MAX.to_le_bytes()),
        (16, (16_u64 * 1024 * 1024 + 1).to_le_bytes()),
        (24, [0; 8]),
        (HEADER as usize, [0; 8]),
        (INDEX as usize, [0; 8]),
    ] {
        let mut source = Container::new(0);
        source.pak.as_mut().unwrap()[at..at + 8].copy_from_slice(&bytes);
        let assets = NativeAddressables::open_with_source(source, CATALOG).unwrap();
        assert_eq!(
            assets.read("pixel").unwrap_err().kind(),
            ErrorKind::InvalidData,
            "{at}"
        );
    }
    for len in [0, 27, INDEX as usize] {
        let mut source = Container::new(0);
        source.pak.as_mut().unwrap().truncate(len);
        let err = AssetPack::open_with_source(source, PAK).err().unwrap();
        assert_eq!(
            err.kind(),
            if len < 28 {
                ErrorKind::UnexpectedEof
            } else {
                ErrorKind::InvalidData
            }
        );
    }
}

#[test]
fn valid_index_crc_cannot_authorize_overlap_overflow_or_out_of_bounds() {
    for offset in [0, SECOND - 1, SECOND + 1, INDEX, u64::MAX] {
        let mut source = Container::new(0);
        source.edit_index(|index| index["files"]["page/pixel.basis"]["offset"] = offset.into());
        let trace = source.trace.clone();
        let error = AssetPack::open_with_source(source, PAK).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert_eq!(trace.reads.lock().unwrap().len(), 2);
    }
}

#[path = "source/cursors.rs"]
mod cursors;

#[test]
fn valid_index_crc_cannot_authorize_an_in_bounds_gap() {
    let mut source = Container::new(0);
    source.edit_index(|index| {
        let first = &mut index["files"]["page/pixel.png"];
        let shorter = &PNG[..PNG.len() - 1];
        first["stored_size"] = shorter.len().into();
        first["original_size"] = shorter.len().into();
        first["checksum"] = crc32fast::hash(shorter).into();
    });
    let err = AssetPack::open_with_source(source, PAK).err().unwrap();
    assert_eq!(err.kind(), ErrorKind::InvalidData);
    assert!(err.to_string().contains("不连续"));
}

#[test]
fn cached_index_rechecks_length_and_catalog_must_match_pack() {
    let source = Container::new(0);
    let trace = source.trace.clone();
    let catalog = AssetCatalog::open_with_source(source, CATALOG).unwrap();
    assert_eq!(catalog.read("page/pixel.png").unwrap(), PNG);
    trace.trim.store(1, Ordering::Relaxed);
    assert_eq!(
        catalog.read("page/pixel.png").unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(trace.reads.lock().unwrap().len(), 3);
    trace.trim.store(0, Ordering::Relaxed);
    assert_eq!(catalog.read("page/pixel.png").unwrap(), PNG);
    let mut source = Container::new(0);
    source.xml = XML.replace("texture", "changed");
    let catalog = AssetCatalog::open_with_source(source, CATALOG).unwrap();
    assert_eq!(
        catalog.read("page/pixel.png").unwrap_err().kind(),
        ErrorKind::InvalidData
    );
}

#[cfg(feature = "build")]
#[test]
fn offline_registry_transcodes_a_stored_texture() {
    use pipit_addressables::{
        basis::{BasisDecoder, TranscodedFormat},
        decoder::DecoderRegistry,
        store::AssetStore,
    };
    let source = Container::new(0);
    let trace = source.trace.clone();
    let assets = NativeAddressables::open_with_source(source, CATALOG).unwrap();
    let mut decoders = DecoderRegistry::new();
    decoders.register("basis", BasisDecoder::default());
    let mut store = AssetStore::new();
    let id = decoders.load(&assets, &mut store, "texture").unwrap();
    let page = store.get(id).unwrap();
    assert_eq!(
        (page.width, page.height, page.format),
        (1, 1, TranscodedFormat::Rgba8Srgb)
    );
    assert_eq!(page.bytes, [0, 0, 0, 255]);
    assets.clear_cache();
    assert_eq!(decoders.load(&assets, &mut store, "texture").unwrap(), id);
    assert_eq!(store.revision(), 1);
    assert_eq!(trace.reads.lock().unwrap()[2..], [(3, SECOND, BASIS.len())]);
}

#[test]
fn injected_source_rejects_noncanonical_aliases_before_any_pack_io() {
    let container = Container::new(0);
    let trace = container.trace.clone();
    let assets = NativeAddressables::open_with_source(container, CATALOG).unwrap();
    for path in [
        "page/./pixel.png",
        "page//pixel.png",
        "page/pixel.png/",
        "./page/pixel.png",
        "page/../page/pixel.png",
        "page/Pixel.png",
        "page/pixel.png.meta",
    ] {
        assert!(assets.read_file(path).is_err(), "{path}");
    }
    for key in ["./pixel", "pixel/", "Pixel", "page/pixel.png"] {
        assert!(assets.read(key).is_err(), "{key}");
    }
    assert_eq!(*trace.opened.lock().unwrap(), [CATALOG]);
    assert!(trace.reads.lock().unwrap().is_empty());
    let file = assets.read_file("page/pixel.png").unwrap();
    assert!(Arc::ptr_eq(&file, &assets.read("pixel").unwrap()));
    assert_eq!(&*file, PNG);
    assert_eq!(*trace.opened.lock().unwrap(), [CATALOG, PAK, PAK]);
}
