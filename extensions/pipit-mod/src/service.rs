use super::*;
use semver::{Version, VersionReq};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

/// Maximum number of methods an exported service may expose.
pub const MAX_SERVICE_METHODS: usize = 64;
/// Maximum number of services one mod may export.
pub const MAX_SERVICES_PER_MOD: usize = 32;
/// Maximum serialized JSON payload for one service call or result.
pub const MAX_SERVICE_JSON_BYTES: usize = 256 << 10;
/// Maximum total binary payload for one service call or result.
pub const MAX_SERVICE_BUFFER_BYTES: usize = 4 << 20;
/// Maximum number of binary buffers in one service payload.
pub const MAX_SERVICE_BUFFERS: usize = 16;
/// Maximum nesting depth for JSON, and maximum number of active owners.
pub const MAX_SERVICE_DEPTH: usize = 8;

/// A VM-neutral service declaration. Method values are host-defined signatures.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceSpec {
    pub id: ResourceId,
    pub version: Version,
    pub methods: BTreeMap<String, String>,
}

impl ServiceSpec {
    pub fn new(id: ResourceId, version: Version, methods: BTreeMap<String, String>) -> Self {
        Self {
            id,
            version,
            methods,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.methods.is_empty() || self.methods.len() > MAX_SERVICE_METHODS {
            return Err(ModError::Quota);
        }
        for (name, signature) in &self.methods {
            if !valid_method_name(name) || signature.is_empty() || signature.len() > 256 {
                return Err(invalid("service method"));
            }
        }
        Ok(())
    }
}

/// A copied message crossing a service boundary. Buffers never alias a VM.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ServicePayload {
    pub value: Json,
    pub buffers: Vec<Vec<u8>>,
}

impl ServicePayload {
    pub fn new(value: Json, buffers: Vec<Vec<u8>>) -> Self {
        Self { value, buffers }
    }

    /// Success needs no complete JSON output buffer. Serialization stops at
    /// the first write that would exceed the compact JSON byte quota.
    pub fn validate(&self) -> Result<()> {
        check_depth(&self.value, 0)?;
        serde_json::to_writer(LimitedCounter(0), &self.value).map_err(|error| {
            if error.is_io() {
                ModError::Quota
            } else {
                invalid(error)
            }
        })?;
        if self.buffers.len() > MAX_SERVICE_BUFFERS {
            return Err(ModError::Quota);
        }
        let mut total = 0usize;
        for buffer in &self.buffers {
            total = total.checked_add(buffer.len()).ok_or(ModError::Quota)?;
        }
        if total > MAX_SERVICE_BUFFER_BYTES {
            return Err(ModError::Quota);
        }
        Ok(())
    }
}

// The only I/O error this sink produces is crossing the inclusive quota.
struct LimitedCounter(usize);

impl std::io::Write for LimitedCounter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX_SERVICE_JSON_BYTES - self.0 {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn check_depth(value: &Json, depth: usize) -> Result<()> {
    if depth > MAX_SERVICE_DEPTH {
        return Err(ModError::Quota);
    }
    match value {
        Json::Array(values) => values.iter().try_for_each(|v| check_depth(v, depth + 1)),
        Json::Object(values) => values.values().try_for_each(|v| check_depth(v, depth + 1)),
        _ => Ok(()),
    }
}

fn valid_method_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.len() <= 64
        && (first == '_' || first.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// VM-independent registry for public services exported by mods.
#[derive(Clone, Debug, Default)]
pub struct ServiceRegistry {
    phase: Phase,
    entries: BTreeMap<ResourceId, ServiceSpec>,
    per_mod: BTreeMap<String, usize>,
    unavailable: BTreeSet<String>,
}

impl ServiceRegistry {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn advance(&mut self, to: Phase) -> Result<()> {
        self.phase.check_next(to)?;
        self.phase = to;
        Ok(())
    }

    /// Register a service during Register and require its resource namespace to
    /// belong to the exporting mod. The registry stores only declarations.
    pub fn export(&mut self, exporter_mod_id: &str, spec: ServiceSpec) -> Result<()> {
        self.phase.check(Phase::Register)?;
        if spec.id.owner() != exporter_mod_id {
            return Err(invalid("foreign service namespace"));
        }
        if self.entries.contains_key(&spec.id) {
            return Err(ModError::Duplicate(spec.id.as_str().into()));
        }
        spec.validate()?;
        let count = self.per_mod.entry(exporter_mod_id.into()).or_default();
        if *count >= MAX_SERVICES_PER_MOD {
            return Err(ModError::Quota);
        }
        *count += 1;
        self.entries.insert(spec.id.clone(), spec);
        Ok(())
    }

    pub fn get(&self, id: &ResourceId) -> Option<&ServiceSpec> {
        self.entries.get(id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&ResourceId, &ServiceSpec)> {
        self.entries.iter()
    }

    /// Mark a provider unavailable after a host fault. Existing declarations
    /// remain inspectable, but resolution and has_service reject the provider.
    pub fn disable_provider(&mut self, provider: &str) {
        self.unavailable.insert(provider.into());
    }

    pub fn provider_available(&self, provider: &str) -> bool {
        !self.unavailable.contains(provider)
    }

    /// Resolve a service only after both capability intersections, an explicit
    /// required/optional dependency, provider availability and SemVer match.
    pub fn resolve<'a>(
        &'a self,
        caller: &Manifest,
        provider: &Manifest,
        host_policy: &BTreeSet<Capability>,
        id: &ResourceId,
        version_req: Option<&VersionReq>,
    ) -> Result<&'a ServiceSpec> {
        let caller_grants = CapabilityGuard::new(caller, host_policy);
        let provider_grants = CapabilityGuard::new(provider, host_policy);
        caller_grants.require(Capability::ServicesUse)?;
        provider_grants.require(Capability::ServicesExport)?;
        if id.owner() != provider.id
            || !declares_dependency(caller, &provider.id)
            || !self.provider_available(&provider.id)
        {
            return Err(ModError::Missing {
                owner: caller.id.clone(),
                dependency: provider.id.clone(),
            });
        }
        let spec = self.get(id).ok_or_else(|| ModError::Missing {
            owner: caller.id.clone(),
            dependency: id.as_str().into(),
        })?;
        if let Some(requirement) = version_req
            && !requirement.matches(&spec.version)
        {
            return Err(ModError::Incompatible {
                owner: caller.id.clone(),
                dependency: id.as_str().into(),
                required: requirement.to_string(),
                found: spec.version.to_string(),
            });
        }
        Ok(spec)
    }

    pub fn has_service(
        &self,
        caller: &Manifest,
        provider: &Manifest,
        host_policy: &BTreeSet<Capability>,
        id: &ResourceId,
        version_req: Option<&VersionReq>,
    ) -> bool {
        self.resolve(caller, provider, host_policy, id, version_req)
            .is_ok()
    }
}

fn declares_dependency(caller: &Manifest, provider: &str) -> bool {
    caller.dependencies.required.contains_key(provider)
        || caller.dependencies.optional.contains_key(provider)
}

/// Deterministic cross-realm call stack. A provider may not re-enter any mod
/// already active in the chain, and the chain has a fixed maximum depth.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CallGuard {
    active: Vec<String>,
}

impl CallGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enter(&mut self, owner: &str) -> Result<()> {
        if self.active.len() >= MAX_SERVICE_DEPTH || self.active.iter().any(|id| id == owner) {
            return Err(ModError::Quota);
        }
        if owner.is_empty() {
            return Err(invalid("empty call owner"));
        }
        self.active.push(owner.into());
        Ok(())
    }

    pub fn leave(&mut self, owner: &str) -> Result<()> {
        if self.active.last().map(String::as_str) == Some(owner) {
            self.active.pop();
            Ok(())
        } else {
            Err(invalid("call stack mismatch"))
        }
    }

    pub fn active_chain(&self) -> &[String] {
        &self.active
    }

    pub fn depth(&self) -> usize {
        self.active.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_matches_compact_json_at_the_boundary() {
        for mut value in [
            serde_json::json!({"嵌套":[true, null, {}, [1, -2.5]], "pad":""}),
            serde_json::json!({"escaped":"\n\t\\\"\u{0001}💡", "pad":""}),
        ] {
            let base = serde_json::to_vec(&value).unwrap().len();
            for n in [base, MAX_SERVICE_JSON_BYTES, MAX_SERVICE_JSON_BYTES + 1] {
                value["pad"] = Json::String("x".repeat(n - base));
                assert_eq!(serde_json::to_vec(&value).unwrap().len(), n);
                let mut counter = LimitedCounter(0);
                let result = serde_json::to_writer(&mut counter, &value);
                let expected = if n <= MAX_SERVICE_JSON_BYTES {
                    result.unwrap();
                    assert_eq!(counter.0, n);
                    Ok(())
                } else {
                    assert!(result.unwrap_err().is_io());
                    Err(ModError::Quota)
                };
                assert_eq!(
                    ServicePayload::new(value.clone(), vec![]).validate(),
                    expected
                );
            }
        }
    }

    fn manifest(id: &str, caps: &[Capability]) -> Manifest {
        Manifest {
            id: id.into(),
            name: id.into(),
            version: "1.0.0".into(),
            api_version: "1".into(),
            authors: Vec::new(),
            description: String::new(),
            dependencies: Dependencies::default(),
            entrypoints: BTreeMap::from([(String::from("sim"), String::from("main.js"))]),
            capabilities: caps.iter().copied().collect(),
            files: BTreeMap::new(),
        }
    }

    #[test]
    fn registry_gates_namespace_phase_and_dependencies() {
        let mut registry = ServiceRegistry::default();
        registry.advance(Phase::Construct).unwrap();
        registry.advance(Phase::Register).unwrap();
        let id = ResourceId::parse("lib:rig").unwrap();
        let spec = ServiceSpec::new(
            id.clone(),
            Version::new(1, 0, 0),
            BTreeMap::from([(String::from("sample"), String::from("(arg) -> payload"))]),
        );
        assert!(registry.export("other", spec.clone()).is_err());
        registry.export("lib", spec).unwrap();
        assert!(matches!(
            registry.export(
                "lib",
                ServiceSpec::new(id, Version::new(1, 0, 0), BTreeMap::new())
            ),
            Err(ModError::Duplicate(_))
        ));
        registry.advance(Phase::Modify).unwrap();
        registry.advance(Phase::Freeze).unwrap();
        assert!(matches!(
            registry.export(
                "lib",
                ServiceSpec::new(
                    ResourceId::parse("lib:other").unwrap(),
                    Version::new(1, 0, 0),
                    BTreeMap::from([(String::from("x"), String::from("x"))])
                )
            ),
            Err(ModError::Phase { .. })
        ));
    }

    #[test]
    fn invalid_specs_and_excess_exports_are_rejected() {
        let mut registry = ServiceRegistry::default();
        registry.advance(Phase::Construct).unwrap();
        registry.advance(Phase::Register).unwrap();
        let mut spec = ServiceSpec::new(
            ResourceId::parse("lib:rig").unwrap(),
            Version::new(1, 0, 0),
            BTreeMap::new(),
        );
        assert_eq!(spec.validate(), Err(ModError::Quota));
        for (method, signature) in [("bad-key", "json"), ("3bad", "json"), ("call", "")] {
            spec.methods = BTreeMap::from([(method.into(), signature.into())]);
            assert!(matches!(spec.validate(), Err(ModError::Invalid(_))));
        }
        spec.methods = (0..=MAX_SERVICE_METHODS)
            .map(|i| (format!("m{i}"), "json".into()))
            .collect();
        assert_eq!(spec.validate(), Err(ModError::Quota));
        spec.methods = BTreeMap::from([("call".into(), "json".into())]);
        for i in 0..MAX_SERVICES_PER_MOD {
            let mut s = spec.clone();
            s.id = ResourceId::parse(&format!("lib:s{i}")).unwrap();
            registry.export("lib", s).unwrap();
        }
        assert_eq!(registry.export("lib", spec), Err(ModError::Quota));
        assert_eq!(registry.iter().count(), MAX_SERVICES_PER_MOD);
    }

    #[test]
    fn resolve_requires_capabilities_dependency_and_version() {
        let mut registry = ServiceRegistry::default();
        registry.advance(Phase::Construct).unwrap();
        registry.advance(Phase::Register).unwrap();
        registry
            .export(
                "provider",
                ServiceSpec::new(
                    ResourceId::parse("provider:service").unwrap(),
                    Version::new(1, 2, 0),
                    BTreeMap::from([(String::from("run"), String::from("json"))]),
                ),
            )
            .unwrap();
        let provider = manifest("provider", &[Capability::ServicesExport]);
        let mut caller = manifest("caller", &[Capability::ServicesUse]);
        caller
            .dependencies
            .required
            .insert("provider".into(), "^1".into());
        let policy = BTreeSet::from([Capability::ServicesExport, Capability::ServicesUse]);
        assert!(registry.has_service(
            &caller,
            &provider,
            &policy,
            &ResourceId::parse("provider:service").unwrap(),
            Some(&VersionReq::parse("^1").unwrap()),
        ));
        assert!(!registry.has_service(
            &caller,
            &provider,
            &policy,
            &ResourceId::parse("provider:service").unwrap(),
            Some(&VersionReq::parse("^2").unwrap()),
        ));
        caller.dependencies.required.clear();
        assert!(!registry.has_service(
            &caller,
            &provider,
            &policy,
            &ResourceId::parse("provider:service").unwrap(),
            None,
        ));
        caller
            .dependencies
            .optional
            .insert("provider".into(), "^1".into());
        let id = ResourceId::parse("provider:service").unwrap();
        assert!(registry.has_service(&caller, &provider, &policy, &id, None));
        for cap in [Capability::ServicesUse, Capability::ServicesExport] {
            let mut grants = policy.clone();
            grants.remove(&cap);
            assert!(matches!(
                registry.resolve(&caller, &provider, &grants, &id, None),
                Err(ModError::CapabilityDenied { capability, .. }) if capability == cap
            ));
        }
        registry.disable_provider("provider");
        assert!(!registry.has_service(&caller, &provider, &policy, &id, None));
        assert!(registry.get(&id).is_some());
    }

    #[test]
    fn payload_and_call_guard_are_bounded() {
        let deep =
            (0..=MAX_SERVICE_DEPTH + 1).fold(Json::Null, |value, _| Json::Array(vec![value]));
        assert_eq!(ServicePayload::default().validate(), Ok(()));
        assert_eq!(
            ServicePayload::new(deep, Vec::new()).validate(),
            Err(ModError::Quota)
        );
        let mut guard = CallGuard::new();
        guard.enter("a").unwrap();
        assert_eq!(guard.enter("a"), Err(ModError::Quota));
        assert!(guard.leave("b").is_err());
        guard.leave("a").unwrap();
        for i in 0..MAX_SERVICE_DEPTH {
            guard.enter(&i.to_string()).unwrap();
        }
        assert_eq!(guard.enter("overflow"), Err(ModError::Quota));
        for i in (0..MAX_SERVICE_DEPTH).rev() {
            guard.leave(&i.to_string()).unwrap();
        }
        for buffers in [
            vec![vec![]; MAX_SERVICE_BUFFERS + 1],
            vec![vec![0; MAX_SERVICE_BUFFER_BYTES], vec![1]],
        ] {
            assert_eq!(
                ServicePayload::new(Json::Null, buffers).validate(),
                Err(ModError::Quota)
            );
        }
        assert_eq!(
            ServicePayload::new(Json::String("x".repeat(MAX_SERVICE_JSON_BYTES)), vec![])
                .validate(),
            Err(ModError::Quota)
        );
        assert!(guard.active_chain().is_empty());
    }
}
