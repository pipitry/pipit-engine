use super::*;
use semver::{Version, VersionReq};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Capability {
    #[serde(rename = "sim.content")]
    Content,
    #[serde(rename = "sim.events")]
    Events,
    #[serde(rename = "sim.modes")]
    Modes,
    #[serde(rename = "ui.screen")]
    Screen,
    #[serde(rename = "ui.hud")]
    Hud,
    #[serde(rename = "render.cpu_mesh")]
    CpuMesh,
    #[serde(rename = "render.gpu_shader")]
    GpuShader,
    #[serde(rename = "assets.override")]
    Assets,
    #[serde(rename = "save.scoped")]
    Save,
    #[serde(rename = "services.export")]
    ServicesExport,
    #[serde(rename = "services.use")]
    ServicesUse,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Dependencies {
    pub required: BTreeMap<String, String>,
    pub optional: BTreeMap<String, String>,
    pub conflicts: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub dependencies: Dependencies,
    pub entrypoints: BTreeMap<String, String>,
    pub capabilities: BTreeSet<Capability>,
    /// Archive asset name to local source path. A host may cook these before packing.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}
impl Manifest {
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > 65536 {
            return Err(ModError::Quota);
        }
        let value: Self = if text.trim_start().starts_with('{') {
            serde_json::from_str(text).map_err(invalid)?
        } else {
            toml::from_str(text).map_err(invalid)?
        };
        value.validate()?;
        Ok(value)
    }
    pub fn validate(&self) -> Result<()> {
        if !segment(&self.id) || self.name.trim().is_empty() || self.entrypoints.is_empty() {
            return Err(invalid("id/name/entrypoints"));
        }
        Version::parse(&self.version).map_err(invalid)?;
        if !VersionReq::parse(&self.api_version)
            .map_err(invalid)?
            .matches(&Version::new(1, 0, 0))
        {
            return Err(ModError::Incompatible {
                owner: self.id.clone(),
                dependency: "api".into(),
                required: self.api_version.clone(),
                found: "1.0.0".into(),
            });
        }
        let deps = &self.dependencies;
        let mut names = BTreeSet::new();
        for (name, req) in deps
            .required
            .iter()
            .chain(&deps.optional)
            .chain(&deps.conflicts)
        {
            if !segment(name) || !names.insert(name) {
                return Err(invalid(name));
            }
            VersionReq::parse(req).map_err(invalid)?;
        }
        for (kind, path) in &self.entrypoints {
            if !matches!(kind.as_str(), "sim" | "client" | "render" | "ui" | "assets")
                || !path.ends_with(".js")
                || !portable(path)
            {
                return Err(invalid(path));
            }
        }
        for (k, v) in &self.files {
            if !portable(k) || !portable(v) {
                return Err(invalid(k));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct CapabilityGuard {
    owner: String,
    allowed: BTreeSet<Capability>,
}
impl CapabilityGuard {
    pub fn new(m: &Manifest, grants: &BTreeSet<Capability>) -> Self {
        Self {
            owner: m.id.clone(),
            allowed: m.capabilities.intersection(grants).copied().collect(),
        }
    }
    pub fn require(&self, capability: Capability) -> Result<()> {
        if self.allowed.contains(&capability) {
            Ok(())
        } else {
            Err(ModError::CapabilityDenied {
                owner: self.owner.clone(),
                capability,
            })
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoadOrderDigest(pub [u8; 32]);
#[derive(Debug)]
pub struct ModLoader {
    pub ids: Vec<String>,
    pub digest: LoadOrderDigest,
}
impl ModLoader {
    /// Each input digest covers the complete package, not just its version.
    pub fn resolve(inputs: impl IntoIterator<Item = (Manifest, [u8; 32])>) -> Result<Self> {
        let mut packages = BTreeMap::new();
        for (m, digest) in inputs {
            m.validate()?;
            let key = m.id.clone();
            if packages.insert(key.clone(), (m, digest)).is_some() {
                return Err(ModError::Duplicate(key));
            }
            if packages.len() > 256 {
                return Err(ModError::Quota);
            }
        }
        let mut graph = BTreeMap::new();
        for (id, (m, _)) in &packages {
            let mut edges = BTreeSet::new();
            let d = &m.dependencies;
            for (name, req) in d.required.iter().chain(&d.optional).chain(&d.conflicts) {
                let Some((other, _)) = packages.get(name) else {
                    if d.required.contains_key(name) {
                        return Err(ModError::Missing {
                            owner: id.clone(),
                            dependency: name.clone(),
                        });
                    }
                    continue;
                };
                let matches = VersionReq::parse(req)
                    .map_err(invalid)?
                    .matches(&Version::parse(&other.version).map_err(invalid)?);
                if d.conflicts.contains_key(name) {
                    if matches {
                        return Err(ModError::Conflict {
                            owner: id.clone(),
                            dependency: name.clone(),
                        });
                    }
                } else if !matches {
                    return Err(ModError::Incompatible {
                        owner: id.clone(),
                        dependency: name.clone(),
                        required: req.clone(),
                        found: other.version.clone(),
                    });
                } else {
                    edges.insert(name.clone());
                }
            }
            graph.insert(id.clone(), edges);
        }
        let mut ids = Vec::new();
        let mut hash = Sha256::new();
        hash.update(b"order:1");
        while !graph.is_empty() {
            let Some((name, _)) = graph.iter().find(|(_, deps)| deps.is_empty()) else {
                return Err(cycle(&graph));
            };
            let key = name.clone();
            graph.remove(&key);
            for deps in graph.values_mut() {
                deps.remove(&key);
            }
            let (m, digest) = &packages[&key];
            hash.update(serde_json::to_vec(m).map_err(invalid)?);
            hash.update(digest);
            ids.push(key);
        }
        Ok(Self {
            ids,
            digest: LoadOrderDigest(hash.finalize().into()),
        })
    }
}
fn cycle(graph: &BTreeMap<String, BTreeSet<String>>) -> ModError {
    let mut path = Vec::new();
    let mut current = graph.keys().next();
    while let Some(name) = current {
        if let Some(start) = path.iter().position(|id| id == name) {
            path.push(name.clone());
            return ModError::Cycle(path.split_off(start));
        }
        path.push(name.clone());
        current = graph.get(name).and_then(BTreeSet::first);
    }
    invalid("inconsistent graph")
}
