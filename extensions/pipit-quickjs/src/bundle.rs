//! PJS1: magic, entry, metadata pairs, ordered modules (name/source/requests), BLAKE3.
//! Strings are UTF-8. All lengths and counts are little-endian u32.
use crate::{JsError, names};
use std::collections::{BTreeMap, BTreeSet};

pub const FORMAT: &[u8; 4] = b"PJS1";
pub(crate) const MAX_BYTES: usize = 16 << 20;
// The engine loads and links static graphs recursively on the native stack.
pub(crate) const MAX_MODULES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleRecord {
    pub source: String,
    /// Original static requests, not OS paths. Mapping is relative to the record's key.
    pub dependencies: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleManifest {
    pub entry: String,
    pub metadata: BTreeMap<String, String>,
    pub modules: BTreeMap<String, ModuleRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle {
    manifest: BundleManifest,
    fingerprint: [u8; 32],
}

fn invalid(message: &str) -> JsError {
    JsError::InvalidBundle(message.into())
}

impl BundleManifest {
    fn validate(&self) -> Result<(), JsError> {
        if self.modules.len() > MAX_MODULES || self.metadata.len() > 256 {
            return Err(invalid("table limit"));
        }
        if !self.modules.contains_key(&self.entry) {
            return Err(JsError::MissingModule(self.entry.clone()));
        }
        for (name, record) in &self.modules {
            if !names::local(name)
                || record.source.contains('\r')
                || record.dependencies.len() > 256
            {
                return Err(invalid("invalid module record"));
            }
            for request in &record.dependencies {
                let target = names::resolve(name, request)?;
                if !names::virtual_name(&target) && !self.modules.contains_key(&target) {
                    return Err(JsError::MissingModule(target));
                }
            }
        }
        Ok(())
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = FORMAT.to_vec();
        fn count(out: &mut Vec<u8>, n: usize) {
            out.extend_from_slice(&(n as u32).to_le_bytes());
        }
        fn string(out: &mut Vec<u8>, s: &str) {
            count(out, s.len());
            out.extend_from_slice(s.as_bytes());
        }
        string(&mut out, &self.entry);
        count(&mut out, self.metadata.len());
        for (key, value) in &self.metadata {
            string(&mut out, key);
            string(&mut out, value);
        }
        count(&mut out, self.modules.len());
        for (name, record) in &self.modules {
            string(&mut out, name);
            string(&mut out, &record.source);
            count(&mut out, record.dependencies.len());
            for dep in &record.dependencies {
                string(&mut out, dep);
            }
        }
        out
    }
}

impl Bundle {
    pub fn manifest(&self) -> &BundleManifest {
        &self.manifest
    }
    pub fn entry(&self) -> &str {
        &self.manifest.entry
    }
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.manifest.encode();
        bytes.extend_from_slice(&self.fingerprint);
        bytes
    }

    #[cfg(feature = "build")]
    pub(crate) fn seal(manifest: BundleManifest) -> Result<Self, JsError> {
        manifest.validate()?;
        let bytes = manifest.encode();
        if bytes.len() + 32 > MAX_BYTES {
            return Err(invalid("size limit"));
        }
        Ok(Self {
            manifest,
            fingerprint: *blake3::hash(&bytes).as_bytes(),
        })
    }

    #[cfg(feature = "checksum")]
    pub fn verify(&self) -> Result<(), JsError> {
        if blake3::hash(&self.manifest.encode()).as_bytes() != &self.fingerprint {
            return Err(invalid("BLAKE3 mismatch"));
        }
        Ok(())
    }

    #[cfg(feature = "checksum")]
    pub fn from_bytes(input: &[u8]) -> Result<Self, JsError> {
        Self::from_bytes_with(input, |bytes| *blake3::hash(bytes).as_bytes())
    }

    /// Dependency-free consumers can supply their own BLAKE3 provider.
    pub fn from_bytes_with(
        input: &[u8],
        hash: impl FnOnce(&[u8]) -> [u8; 32],
    ) -> Result<Self, JsError> {
        if input.len() > MAX_BYTES || input.len() < 36 || !input.starts_with(FORMAT) {
            return Err(invalid("version or size"));
        }
        let (body, checksum) = input.split_at(input.len() - 32);
        let fingerprint = hash(body);
        if fingerprint != checksum {
            return Err(invalid("BLAKE3 mismatch"));
        }
        let mut reader = Reader(&body[4..]);
        let entry = reader.string()?;
        let mut metadata = BTreeMap::new();
        for _ in 0..reader.count(256)? {
            metadata.insert(reader.string()?, reader.string()?);
        }
        let mut modules = BTreeMap::new();
        for _ in 0..reader.count(MAX_MODULES)? {
            let name = reader.string()?;
            let source = reader.string()?;
            let mut dependencies = BTreeSet::new();
            for _ in 0..reader.count(256)? {
                dependencies.insert(reader.string()?);
            }
            modules.insert(
                name,
                ModuleRecord {
                    source,
                    dependencies,
                },
            );
        }
        let manifest = BundleManifest {
            entry,
            metadata,
            modules,
        };
        manifest.validate()?;
        if !reader.0.is_empty() || manifest.encode() != body {
            return Err(invalid("noncanonical data"));
        }
        Ok(Self {
            manifest,
            fingerprint,
        })
    }
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn count(&mut self, limit: usize) -> Result<usize, JsError> {
        let (word, rest) = self
            .0
            .split_first_chunk::<4>()
            .ok_or_else(|| invalid("truncated count"))?;
        self.0 = rest;
        let n = u32::from_le_bytes(*word) as usize;
        if n > limit {
            return Err(invalid("oversized field"));
        }
        Ok(n)
    }
    fn string(&mut self) -> Result<String, JsError> {
        let len = self.count(MAX_BYTES)?;
        let (bytes, rest) = self
            .0
            .split_at_checked(len)
            .ok_or_else(|| invalid("truncated string"))?;
        self.0 = rest;
        String::from_utf8(bytes.to_vec()).map_err(|_| invalid("expected UTF-8"))
    }
}
