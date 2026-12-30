//! PMOD1: sorted length-prefixed records followed by a SHA-256 integrity tag.
use super::*;
use sha2::{Digest, Sha256};
pub const MAX_ARCHIVE: usize = 16 << 20;
pub fn portable(path: &str) -> bool {
    path.len() <= 240 && path.split('/').all(segment)
}
#[derive(Clone, Debug)]
pub struct Archive(BTreeMap<String, Vec<u8>>);
impl Archive {
    pub fn new(files: BTreeMap<String, Vec<u8>>) -> Result<Self> {
        if files.is_empty() || files.len() > 256 {
            return Err(ModError::Quota);
        }
        let mut left = MAX_ARCHIVE - 37;
        for (name, data) in &files {
            if !portable(name) {
                return Err(invalid(name));
            }
            left = left
                .checked_sub(8 + name.len() + data.len())
                .ok_or(ModError::Quota)?;
        }
        Ok(Self(files))
    }
    pub fn get(&self, path: &str) -> Result<&[u8]> {
        self.0
            .get(path)
            .map(Vec::as_slice)
            .ok_or_else(|| invalid(path))
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut out = b"PMOD1".to_vec();
        for (name, data) in &self.0 {
            for bytes in [name.as_bytes(), data] {
                out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                out.extend_from_slice(bytes)
            }
        }
        out.extend_from_slice(&Sha256::digest(&out));
        out
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if !(37..=MAX_ARCHIVE).contains(&bytes.len()) {
            return Err(ModError::Quota);
        }
        let (payload, digest) = bytes.split_at(bytes.len() - 32);
        if &Sha256::digest(payload)[..] != digest {
            return Err(ModError::Integrity);
        }
        let mut cursor = payload.strip_prefix(b"PMOD1").ok_or(ModError::Integrity)?;
        let mut files = BTreeMap::new();
        while !cursor.is_empty() {
            let name = std::str::from_utf8(take(&mut cursor)?).map_err(invalid)?;
            if !portable(name)
                || files.len() >= 256
                || files
                    .last_key_value()
                    .is_some_and(|(k, _): (&String, _)| k.as_str() >= name)
            {
                return Err(invalid("noncanonical entry"));
            }
            files.insert(name.to_owned(), take(&mut cursor)?.to_vec());
        }
        Self::new(files)
    }
}
fn take<'a>(cursor: &mut &'a [u8]) -> Result<&'a [u8]> {
    let (size, rest) = cursor.split_first_chunk::<4>().ok_or(ModError::Integrity)?;
    let (value, next) = rest
        .split_at_checked(u32::from_le_bytes(*size) as usize)
        .ok_or(ModError::Integrity)?;
    *cursor = next;
    Ok(value)
}
