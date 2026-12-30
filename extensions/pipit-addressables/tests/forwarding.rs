//! Downstream code written against the original, independently borrowed `open`.
use pipit_addressables::{AssetReadSource, DynSource, NativeAddressables};
use std::{
    io::{self, Cursor, Read, Seek},
    path::Path,
};

struct Logged<S>(S);

impl<S: AssetReadSource> AssetReadSource for Logged<S> {
    fn open(&self, path: &Path) -> io::Result<impl Read + Seek> {
        self.0.open(path)
    }
}

fn forward<S: AssetReadSource>(source: &S, key: &Path) -> io::Result<impl Read + Seek> {
    source.open(key)
}

fn open_static<S: AssetReadSource>(source: S, key: &Path) -> io::Result<NativeAddressables<S>> {
    NativeAddressables::open_with_source(source, key)
}

// The result may vary with *both* input lifetimes, not one fixed cursor type.
trait Opens<'s, 'k, S: 's>: FnOnce(&'s S, &'k Path) -> io::Result<Self::Reader> {
    type Reader: Read + Seek;
}
impl<'s, 'k, S: 's, F, R: Read + Seek> Opens<'s, 'k, S> for F
where
    F: FnOnce(&'s S, &'k Path) -> io::Result<R>,
{
    type Reader = R;
}

fn check_method<S: AssetReadSource + 'static>() {
    fn independent<S: 'static>(_: impl for<'s, 'k> Opens<'s, 'k, S>) {}
    independent::<S>(S::open);
}

struct Memory(Vec<u8>);
impl AssetReadSource for Memory {
    fn open(&self, _: &Path) -> io::Result<impl Read + Seek> {
        Ok(Cursor::new(self.0.as_slice()))
    }
}

#[test]
fn static_and_erased_sources_accept_generic_forwarders() -> io::Result<()> {
    check_method::<Logged<Memory>>();
    let xml = br#"<catalog version="1" platform="android"/>"#;
    let source = Logged(Memory(xml.to_vec()));
    let key = Path::new("catalog.xml");
    let mut bytes = Vec::new();
    forward(&source, key)?.read_to_end(&mut bytes)?;
    assert_eq!(bytes, xml);
    let direct = open_static(Logged(Memory(bytes)), key)?;
    let assets = NativeAddressables::open_with_source(DynSource::new(source), key)?;
    assert_eq!(direct.catalog().platform(), assets.catalog().platform());
    Ok(())
}
