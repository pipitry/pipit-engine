//! Native graphics ownership, exact Cargo identities and resolved capabilities.
use crate::{
    arch::{Dep, Package},
    *,
};
use serde::Deserialize;
use toml::Value;
pub const RWH: &str = "raw-window-handle";
const SDL: &str = "crates/pipit-sdl/Cargo.toml";
const OWNER: &str = "pipit-wgpu";
const PATH: &str = "crates/pipit-wgpu/Cargo.toml";
const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";
const WGPU: &[&str] = &["std", "vulkan", "metal", "dx12", "wgsl", "naga-ir"];
#[derive(Deserialize)]
struct Pin {
    name: String,
    version: String,
    source: String,
    parents: Vec<String>,
}
fn pins() -> &'static [Pin] {
    #[derive(Deserialize)]
    struct Document {
        package: Vec<Pin>,
    }
    static PINS: OnceLock<Vec<Pin>> = OnceLock::new();
    PINS.get_or_init(|| {
        toml::from_str::<Document>(include_str!("../workspace/graphics.toml"))
            .map(|d| d.package)
            .unwrap_or_default()
    })
}
pub fn restricted(name: &str) -> bool {
    !matches!(name, "hashbrown" | "foldhash") && pins().iter().any(|p| p.name == name)
}
fn protected(id: &Identity) -> bool {
    restricted(&id.0) || pins().iter().any(|p| p.name == id.0 && p.version == id.1)
}
fn flags(name: &str) -> &'static [&'static str] {
    match name {
        "wgpu" => WGPU,
        "naga" => &["spv-in", "wgsl-in"],
        "pipit-pshd" => &["portable"],
        _ => &[],
    }
}
pub fn sdl_features(t: &Value) -> Result<()> {
    let features = t
        .get("features")
        .and_then(Value::as_table)
        .context("missing SDL features")?;
    let expected: [(&str, &[&str]); 5] = [
        ("default", &[]),
        ("window", &["dep:cc", "dep:raw-window-handle"]),
        ("gpu", &["dep:cc"]),
        ("audio", &["dep:cc"]),
        ("full", &["gpu", "audio", "window"]),
    ];
    ensure!(features.len() == expected.len(), "unexpected SDL feature");
    for (gate, flags) in expected {
        let entries = features
            .get(gate)
            .and_then(Value::as_array)
            .context("missing SDL gate")?;
        ensure!(
            entries.len() == flags.len()
                && flags
                    .iter()
                    .all(|f| entries.iter().any(|v| v.as_str() == Some(f))),
            "invalid SDL gate {gate}"
        );
    }
    ensure!(
        t.get("dependencies").and_then(|d| d.get(RWH)).is_some(),
        "missing SDL window handles"
    );
    Ok(())
}

pub fn edge(p: &Package, d: &Dep) -> bool {
    let sdl = p.name == "pipit-sdl" && d.name == RWH;
    if !sdl && p.name != OWNER
        || d.kind.is_some()
        || d.target.is_some()
        || d.rename.is_some()
        || d.optional != sdl
        || sdl && !d.isolated_under(p, "window", Some("full"))
        || d.uses_default_features
        || d.forwarded(p).next().is_some()
    {
        return false;
    }
    let valid = match d.name.as_str() {
        "wgpu" => d.req == "=31.0.1",
        RWH => d.req == "^0.6.2",
        "pollster" => d.req == "^1.0.3",
        "naga" => d.req == "=31.0.1",
        "pipit-gpu" | "pipit-pshd" => d.path.is_some() && d.source.is_none(),
        _ => return false,
    };
    valid
        && d.features
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            == flags(&d.name).iter().copied().collect()
        && (d.name.starts_with("pipit-")
            || d.path.is_none() && d.registry.is_none() && d.source.as_deref() == Some(REGISTRY))
}
fn array(spec: &Value, expected: &[&str]) -> bool {
    spec.get("features")
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>()
                == expected.iter().copied().collect()
                && a.len() == expected.len()
        })
}
pub fn declaration(path: &str, table: &str, key: &str, name: &str, spec: &Value) -> bool {
    if key != "dependencies" {
        return false;
    }
    let Some(fields) = spec.as_table() else {
        return false;
    };
    if path == "Cargo.toml" && table == "workspace" {
        return match name {
            "wgpu" => {
                fields.len() == 3
                    && spec["version"].as_str() == Some("=31.0.1")
                    && spec["default-features"].as_bool() == Some(false)
                    && array(spec, WGPU)
            }
            RWH => {
                fields.len() == 2
                    && spec.get("version").and_then(Value::as_str) == Some("0.6.2")
                    && spec.get("default-features").and_then(Value::as_bool) == Some(false)
            }
            "pollster" => {
                fields.len() == 2
                    && spec["version"].as_str() == Some("1.0.3")
                    && spec["default-features"].as_bool() == Some(false)
            }
            _ => false,
        };
    }
    if path == SDL && name == RWH {
        return table == "package"
            && fields.len() == 2
            && ["workspace", "optional"]
                .iter()
                .all(|field| spec.get(*field).and_then(Value::as_bool) == Some(true));
    }
    if path != PATH
        || table != "package"
        || spec.get("workspace").and_then(Value::as_bool) != Some(true)
    {
        return false;
    }
    let flags = flags(name);
    matches!(
        name,
        RWH | "wgpu" | "pollster" | "naga" | "pipit-pshd" | "pipit-gpu"
    ) && if flags.is_empty() || name == "wgpu" {
        fields.len() == 1
    } else {
        fields.len() == 2 && array(spec, flags)
    }
}
// xtask inherits workspace.package.version, just like every audited member.
pub(crate) const WORKSPACE: &str = env!("CARGO_PKG_VERSION");
fn member(name: &str) -> bool {
    arch::pipit(name) || arch::tool(name) || arch::publish::EXTENSIONS.contains(&name)
}
type Identity = (String, String, String);
fn identity(p: &Value) -> Result<Identity> {
    Ok((
        p["name"].as_str().context("missing lock name")?.into(),
        p["version"]
            .as_str()
            .context("missing lock version")?
            .into(),
        p.get("source").and_then(Value::as_str).unwrap_or("").into(),
    ))
}
fn key(i: &Identity) -> String {
    if member(&i.0) {
        // Only normalized after checking the exact local identity in lock_at.
        format!("{}|workspace|", i.0)
    } else {
        format!("{}|{}|{}", i.0, i.1, i.2)
    }
}
fn resolve<'a>(dep: &str, graph: &'a BTreeMap<Identity, &Value>) -> Result<&'a Identity> {
    let words: Vec<_> = dep.split_whitespace().collect();
    let name = words.first().context("empty lock edge")?;
    ensure!(words.len() <= 3, "malformed lock edge");
    let mut found = graph.keys().filter(|i| {
        i.0 == *name
            && words.get(1).is_none_or(|v| i.1 == *v)
            && words
                .get(2)
                .is_none_or(|s| i.2 == s.trim_matches(['(', ')']))
    });
    let id = found.next().context("unresolved lock edge")?;
    ensure!(found.next().is_none(), "ambiguous lock edge");
    Ok(id)
}
/// Resolve every edge with all three identity components. Every sensitive
/// identity must have exactly the pinned incoming set and an authorized root.
pub fn lock(entries: &[Value]) -> Result<()> {
    lock_at(entries, WORKSPACE)
}
fn lock_at(entries: &[Value], workspace: &str) -> Result<()> {
    let mut graph = BTreeMap::new();
    for p in entries {
        let id = identity(p)?;
        if member(&id.0) {
            ensure!(
                id.1 == workspace && p.get("source").is_none(),
                "invalid workspace identity {id:?}"
            );
        }
        ensure!(graph.insert(id, p).is_none(), "duplicate lock identity");
    }
    let mut incoming: BTreeMap<Identity, BTreeSet<String>> = BTreeMap::new();
    let mut adjacency = BTreeMap::new();
    for (owner, p) in &graph {
        let mut children = Vec::new();
        for edge in p
            .get("dependencies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = resolve(edge.as_str().context("non-string lock edge")?, &graph)?;
            ensure!(id.0 != shader::COMPILER, "compiler is not a library");
            if protected(id) {
                incoming.entry(id.clone()).or_default().insert(key(owner));
            }
            children.push(id.clone());
        }
        adjacency.insert(owner.clone(), children);
    }
    let mut reached = BTreeSet::new();
    let mut pending: Vec<_> = graph
        .keys()
        .filter(|i| i.0 == OWNER || i.0 == shader::COMPILER)
        .cloned()
        .collect();
    while let Some(id) = pending.pop() {
        if reached.insert(id.clone()) {
            pending.extend(adjacency.get(&id).into_iter().flatten().cloned());
        }
    }
    for id in graph.keys().filter(|i| protected(i)) {
        let pin = pins()
            .iter()
            .find(|p| p.name == id.0 && p.version == id.1 && p.source == id.2)
            .with_context(|| format!("unapproved graphics package identity {id:?}"))?;
        ensure!(reached.contains(id), "orphan graphics package {}", id.0);
        let actual = incoming.get(id).cloned().unwrap_or_default();
        ensure!(
            !actual.is_empty() && actual == pin.parents.iter().cloned().collect(),
            "unapproved incoming graphics edge {} {actual:?}",
            id.0
        );
    }
    Ok(())
}
#[derive(Deserialize)]
struct Row {
    name: String,
    version: String,
    features: String,
}
fn backend_rows() -> &'static [Row] {
    #[derive(Deserialize)]
    struct Rows {
        package: Vec<Row>,
    }
    static ROWS: OnceLock<Vec<Row>> = OnceLock::new();
    ROWS.get_or_init(|| {
        toml::from_str::<Rows>(include_str!("../workspace/wgpu-closure.toml"))
            .map(|d| d.package)
            .unwrap_or_default()
    })
}
pub fn in_backend(name: &str, features: &str) -> bool {
    backend_rows()
        .iter()
        .any(|r| r.name == name && closure::standalone::exact(features, &r.features))
}
pub fn row(root: &str, name: &str, version: Option<&str>, features: &str) -> Option<bool> {
    row_at(root, name, version, features, WORKSPACE)
}
fn row_at(
    root: &str,
    name: &str,
    version: Option<&str>,
    features: &str,
    workspace: &str,
) -> Option<bool> {
    let pin = pins()
        .iter()
        .find(|p| p.name == name && Some(p.version.as_str()) == version);
    if root == OWNER {
        let rows = backend_rows();
        return Some(
            rows.iter().any(|r| {
                r.name == name
                    && if member(name) {
                        r.version == "workspace" && version == Some(workspace)
                    } else {
                        Some(r.version.as_str()) == version
                    }
                    && closure::standalone::exact(features, &r.features)
            }) || name == OWNER
                && version == Some(workspace)
                && closure::standalone::exact(features, "default"),
        );
    }
    if name == RWH {
        // Only these roots can reach SDL/window. The per-root validator
        // checks the selected subsystem and requires both rows together.
        return Some(
            pin.is_some()
                && closure::standalone::exact(features, "")
                && arch::listed(
                    "pipit-sdl pipit-window pipit-2d pipit-full pipit-engine",
                    root,
                ),
        );
    }
    if pin.is_some() && !shader::restricted(name) && !matches!(name, "hashbrown" | "foldhash") {
        Some(false)
    } else {
        None
    }
}
pub fn wgsl(path: &str) -> bool {
    matches!(
        path,
        "crates/pipit-wgpu/src/shaders/mipmap.wgsl"
            | "crates/pipit-wgpu/src/shaders/blit.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/triangle.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/tint.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/copy.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/panels.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/solid.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/sampleGrid.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/typed.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/constant.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/vertices.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/initialize.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/increment.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/copyValue.wgsl"
            | "crates/pipit-wgpu/tests/fixtures/lod.wgsl"
    )
}
#[cfg(test)]
mod tests;
