//! Offline-only dependencies. Keep shared registry packages (e.g. bytemuck)
//! unrestricted, but pin every new package identity in the shader closure.
use crate::{
    arch::{Dep, Package, listed},
    *,
};
use toml::Value;

pub const COMPILER: &str = "pipit-shaderc";
const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";
const MANIFEST: &str = "tools/pipit-shaderc/Cargo.toml";

// (name, locked version, allowed direct parents, resolved features).
// The two older hash table crates coexist with unrelated, newer versions.
const PRIVATE: &[(&str, &str, &str, &str)] = &[
    ("naga", "31.0.1", COMPILER, "spv-in,wgsl-in,wgsl-out"),
    ("naga-types", "31.0.1", "naga", ""),
    ("spirv", "0.4.0+sdk-1.4.341.0", "naga", ""),
    ("cfg_aliases", "0.2.2", "naga", ""),
    ("bit-set", "0.11.1", "naga", ""),
    ("bit-vec", "0.10.2", "bit-set", ""),
    ("codespan-reporting", "0.13.1", "naga", ""),
    (
        "unicode-width",
        "0.2.3",
        "codespan-reporting",
        "cjk,default",
    ),
    ("rustc-hash", "1.1.0", "naga naga-types", ""),
    ("half", "2.7.1", "naga", "num-traits"),
    ("crunchy", "0.2.4", "half", "default,limit_128"),
    ("petgraph", "0.8.3", "naga", "graphmap"),
    ("fixedbitset", "0.5.9", "petgraph", ""),
    (
        "hashbrown",
        "0.15.5",
        "petgraph",
        "default-hasher,inline-more",
    ),
    ("foldhash", "0.1.5", "hashbrown", ""),
];

fn shared(name: &str) -> bool {
    matches!(name, "hashbrown" | "foldhash")
}

pub fn restricted(name: &str) -> bool {
    !shared(name) && PRIVATE.iter().any(|p| p.0 == name)
}

pub fn edge(p: &Package, d: &Dep) -> bool {
    if p.name != COMPILER
        || d.kind.is_some()
        || d.target.is_some()
        || d.rename.is_some()
        || d.optional
        || d.uses_default_features
        || d.forwarded(p).next().is_some()
    {
        return false;
    }
    match d.name.as_str() {
        "naga" => {
            d.features == ["spv-in", "wgsl-in", "wgsl-out"]
                && d.req == "=31.0.1"
                && d.path.is_none()
                && d.registry.is_none()
                && d.source.as_deref() == Some(REGISTRY)
        }
        "pipit-pshd" => {
            d.features == ["encode", "portable"] && d.path.is_some() && d.source.is_none()
        }
        _ => false,
    }
}

/// Weak forwarding may name a renamed, target-specific dependency.
pub fn reader_aliases<'a>(t: &'a Value, aliases: &mut BTreeSet<&'a str>) {
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(deps) = t.get(key).and_then(Value::as_table) {
            for (alias, spec) in deps {
                if spec.get("package").and_then(Value::as_str) == Some("pipit-pshd") {
                    aliases.insert(alias);
                }
            }
        }
    }
    if let Some(targets) = t.get("target").and_then(Value::as_table) {
        for target in targets.values() {
            reader_aliases(target, aliases);
        }
    }
}

pub fn declaration(path: &str, table: &str, key: &str, name: &str, spec: &Value) -> bool {
    if key != "dependencies" {
        return false;
    }
    let Some(fields) = spec.as_table().filter(|t| t.len() == 2) else {
        return false;
    };
    if path == "Cargo.toml" && table == "workspace" && name == "naga" {
        return fields.get("version").and_then(Value::as_str) == Some("=31.0.1")
            && fields.get("default-features").and_then(Value::as_bool) == Some(false);
    }
    let flags: &[&str] = match name {
        "naga" => &["spv-in", "wgsl-in", "wgsl-out"],
        "pipit-pshd" => &["encode", "portable"],
        _ => return false,
    };
    path == MANIFEST
        && table == "package"
        && fields.get("workspace").and_then(Value::as_bool) == Some(true)
        && fields
            .get("features")
            .and_then(Value::as_array)
            .is_some_and(|a| {
                a.iter()
                    .map(Value::as_str)
                    .eq(flags.iter().copied().map(Some))
            })
}

// Check *every* incoming edge, not just reachability from the permitted root.
// This also catches a workspace root reaching Naga via a shared registry node.
pub fn lock(entries: &[Value]) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut incoming = BTreeSet::new();
    let mut compiler = false;
    for entry in entries {
        let owner = entry["name"].as_str().context("missing lock name")?;
        let version = entry["version"].as_str().context("missing version")?;
        if owner == COMPILER {
            ensure!(
                !compiler && entry.get("source").is_none(),
                "invalid shaderc lock owner"
            );
            compiler = true;
        }
        if let Some(&(name, required, _, _)) = PRIVATE
            .iter()
            .find(|p| p.0 == owner && (!shared(owner) || p.1 == version))
        {
            ensure!(
                version == required
                    && entry.get("source").and_then(Value::as_str) == Some(REGISTRY)
                    && seen.insert(name),
                "wrong or duplicate shader package: {name} {version}"
            );
        }
        let Some(deps) = entry.get("dependencies") else {
            continue;
        };
        for dep in deps.as_array().context("invalid lock dependencies")? {
            let mut fields = dep
                .as_str()
                .context("invalid lock edge")?
                .split_whitespace();
            let child = fields.next().context("empty lock edge")?;
            ensure!(child != COMPILER, "{owner} cannot depend on shaderc");
            let pin = fields.next();
            if let Some(&(name, required, parents, _)) = PRIVATE.iter().find(|p| p.0 == child) {
                if shared(child) && pin.is_some_and(|v| v != required) {
                    continue;
                }
                ensure!(
                    listed(parents, owner)
                        && (owner != "hashbrown" || version == "0.15.5")
                        && pin.is_none_or(|v| v == required)
                        && fields.next().is_none(),
                    "unauthorized shader edge: {owner} -> {name}"
                );
                incoming.insert(name);
            }
        }
    }
    ensure!(
        seen == incoming && seen.len() == if compiler { PRIVATE.len() } else { 0 },
        "incomplete or orphaned shader lock graph: {seen:?} vs {incoming:?}"
    );
    Ok(())
}

pub fn row(root: &str, name: &str, version: Option<&str>, flags: &str) -> Option<bool> {
    let (_, pin, _, features) = PRIVATE
        .iter()
        .find(|p| p.0 == name && (!shared(name) || version == Some(p.1)))?;
    Some(root == COMPILER && version == Some(*pin) && closure::standalone::exact(flags, features))
}

pub fn required(packages: &BTreeSet<&str>) -> bool {
    PRIVATE.iter().all(|p| packages.contains(p.0))
}

#[cfg(test)]
mod tests;
