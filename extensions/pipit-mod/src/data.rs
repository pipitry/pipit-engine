use super::*;
/// Quotas include key bytes. No unchecked deserialize path to a live store.
#[derive(Clone, Debug)]
pub struct ScopedStorage {
    quota: usize,
    scopes: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
}
impl ScopedStorage {
    pub fn new(quota: usize) -> Self {
        Self {
            quota: quota.min(1 << 20),
            scopes: BTreeMap::new(),
        }
    }
    pub fn get(&self, owner: &str, key: &str) -> Option<&[u8]> {
        self.scopes.get(owner)?.get(key).map(Vec::as_slice)
    }
    pub fn set(&mut self, owner: &str, key: &str, bytes: Vec<u8>) -> Result<()> {
        if !segment(owner) || !segment(key) {
            return Err(invalid("storage key"));
        }
        if !self.scopes.contains_key(owner) && self.scopes.len() >= 256 {
            return Err(ModError::Quota);
        }
        let current = self.scopes.get(owner);
        let used: usize = current
            .into_iter()
            .flatten()
            .filter(|(k, _)| k.as_str() != key)
            .map(|(k, v)| k.len() + v.len())
            .sum();
        if used + key.len() + bytes.len() > self.quota
            || current.is_some_and(|m| m.len() >= 256 && !m.contains_key(key))
        {
            return Err(ModError::Quota);
        }
        self.scopes
            .entry(owner.into())
            .or_default()
            .insert(key.into(), bytes);
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(&self.scopes).map_err(invalid)
    }
    pub fn restore(quota: usize, bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 32 << 20 {
            return Err(ModError::Quota);
        }
        let mut out = Self::new(quota);
        let scopes: BTreeMap<String, BTreeMap<String, Vec<u8>>> =
            serde_json::from_slice(bytes).map_err(invalid)?;
        for (id, scope) in scopes {
            for (key, data) in scope {
                out.set(&id, &key, data)?
            }
        }
        Ok(out)
    }
}
#[derive(Clone, Default)]
pub struct VirtualOverlay<T>(BTreeMap<String, Vec<(String, T)>>);
impl<T> VirtualOverlay<T> {
    pub fn insert(&mut self, owner: &str, key: &str, value: T) {
        self.0
            .entry(key.into())
            .or_default()
            .push((owner.into(), value));
    }
    pub fn lookup(&self, key: &str) -> Option<(&str, &T)> {
        self.layers(key).next()
    }
    pub fn layers(&self, key: &str) -> impl Iterator<Item = (&str, &T)> {
        self.0
            .get(key)
            .into_iter()
            .flatten()
            .rev()
            .map(|(k, v)| (k.as_str(), v))
    }
}
