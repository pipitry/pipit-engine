//! Deterministic mod contracts. VM, filesystem, renderer and trust roots belong to the host.
#![forbid(unsafe_code)]

mod archive;
mod batch;
mod data;
mod events;
mod manifest;
mod profiler;
mod registry;
mod render;
mod service;
pub use archive::*;
pub use batch::*;
pub use data::*;
pub use events::*;
pub use manifest::*;
use pipit_quickjs::{Bundle, BundleManifest, JsError, ModuleRecord, SandboxLimits};
pub use profiler::*;
pub use registry::*;
pub use render::*;
pub use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
pub use service::*;
use std::collections::{BTreeMap, BTreeSet};

pub type Result<T> = std::result::Result<T, ModError>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModError {
    Invalid(String),
    Duplicate(String),
    Cycle(Vec<String>),
    Missing {
        owner: String,
        dependency: String,
    },
    Incompatible {
        owner: String,
        dependency: String,
        required: String,
        found: String,
    },
    Conflict {
        owner: String,
        dependency: String,
    },
    CapabilityDenied {
        owner: String,
        capability: Capability,
    },
    Phase {
        expected: Phase,
        actual: Phase,
    },
    Quota,
    Integrity,
    Script(JsError),
}
impl std::fmt::Display for ModError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ModError {}
impl From<JsError> for ModError {
    fn from(error: JsError) -> Self {
        Self::Script(error)
    }
}
fn invalid(e: impl ToString) -> ModError {
    ModError::Invalid(e.to_string())
}

pub trait ModScriptEngine {
    type Instance: ModScriptInstance;
    fn construct(
        &self,
        manifest: &Manifest,
        bundle: &Bundle,
        limits: SandboxLimits,
        seed: u64,
    ) -> Result<Self::Instance>;
}
pub trait ModScriptInstance {
    type Message;
    fn call(&mut self, tick_ms: i64, handler: &str, arg: &Self::Message) -> Result<Self::Message>;
}
/// Inspect the exact static entry the loader is about to mount.
pub fn entry_record(bundle: &Bundle) -> Result<&ModuleRecord> {
    let BundleManifest { modules, entry, .. } = bundle.manifest();
    modules.get(entry).ok_or_else(|| invalid("missing entry"))
}

fn segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b))
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ResourceId(String);
impl ResourceId {
    pub fn parse(s: &str) -> Result<Self> {
        if let Some((ns, path)) = s.split_once(':')
            && s.len() <= 192
            && segment(ns)
            && path.split('/').all(segment)
        {
            return Ok(Self(s.into()));
        }
        Err(invalid(s))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn owner(&self) -> &str {
        self.0.split_once(':').map_or("", |p| p.0)
    }
}
impl TryFrom<String> for ResourceId {
    type Error = ModError;
    fn try_from(value: String) -> Result<Self> {
        Self::parse(&value)
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct TagId(ResourceId);
impl TagId {
    pub fn parse(s: &str) -> Result<Self> {
        Ok(Self(ResourceId::parse(
            s.strip_prefix('#').ok_or_else(|| invalid(s))?,
        )?))
    }
}
