//! Synchronous decoding. Secondary addresses are data, not implicit I/O.
#![forbid(unsafe_code)]

use crate::{
    NativeAddressables, PackSource,
    store::{AssetId, AssetStore},
};
use std::{collections::HashMap, io, path::Path};

#[derive(Debug, PartialEq, Eq)]
pub struct DecodedAsset<T> {
    pub value: T,
    pub dependencies: Vec<String>,
}

pub trait AssetDecoder<T>: Send + Sync {
    fn decode(&self, bytes: &[u8]) -> io::Result<DecodedAsset<T>>;
}

impl<T, F> AssetDecoder<T> for F
where
    F: Fn(&[u8]) -> io::Result<DecodedAsset<T>> + Send + Sync,
{
    fn decode(&self, bytes: &[u8]) -> io::Result<DecodedAsset<T>> {
        self(bytes)
    }
}

/// One registry per output type, with arbitrary format keys or file extensions.
/// Use a separate store per catalog/version. A logical address identifies one
/// decoded value until explicitly removed, even if the decoder is replaced.
pub struct DecoderRegistry<T> {
    formats: HashMap<String, Box<dyn AssetDecoder<T>>>,
}

impl<T> Default for DecoderRegistry<T> {
    fn default() -> Self {
        Self {
            formats: HashMap::new(),
        }
    }
}

fn format_key(key: &str) -> String {
    key.trim_start_matches('.').to_ascii_lowercase()
}

impl<T> DecoderRegistry<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, key: &str, decoder: impl AssetDecoder<T> + 'static) {
        self.formats.insert(format_key(key), Box::new(decoder));
    }

    pub fn decode(&self, key: &str, bytes: &[u8]) -> io::Result<DecodedAsset<T>> {
        self.formats
            .get(&format_key(key))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("unknown decoder: {key}"),
                )
            })?
            .decode(bytes)
    }

    /// Decodes at most once per live address; failed attempts do not mutate the store.
    pub fn decode_into(
        &self,
        store: &mut AssetStore<T>,
        address: &str,
        key: &str,
        bytes: &[u8],
    ) -> io::Result<AssetId<T>> {
        if let Some(id) = store.by_address(address) {
            return Ok(id);
        }
        let DecodedAsset {
            value,
            dependencies,
        } = self.decode(key, bytes)?;
        Ok(store.add(Some(address), value, dependencies))
    }

    /// Select by resolved filename, not the logical address (which need not have a suffix).
    pub fn load(
        &self,
        assets: &NativeAddressables<impl PackSource>,
        store: &mut AssetStore<T>,
        address: &str,
    ) -> io::Result<AssetId<T>> {
        if let Some(id) = store.by_address(address) {
            return Ok(id);
        }
        let path = assets.catalog().resolve(address)?;
        let key = Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        self.decode_into(store, address, key, &assets.read_file(path)?)
    }
}
