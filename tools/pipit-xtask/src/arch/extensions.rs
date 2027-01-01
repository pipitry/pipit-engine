//! Local package identities come from Cargo, never import names or selected features.
use super::*;
use arch_contract::{Fault, Kind, Node, Release, validate};
use publish::Policy;

// A source module, not a runtime dependency or a second proof model.
#[path = "../../../../crates/pipit-core/src/arch_contract.rs"]
mod arch_contract;
mod capabilities;
mod transition;
pub use capabilities::edge;
pub use transition::required_forward;

const LIMIT: usize = u64::BITS as usize;
const PENDING: &str = "pending-license-review";

pub fn candidate(name: &str) -> bool {
    name.starts_with("pipit-") && !pipit(name) && !tool(name)
}

// Split the sentinels so the checker and its own fixtures are scanned too.
pub(crate) fn host_token(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        concat!("pv", "z"),
        concat!("zom", "bie"),
        concat!("pea", "shooter"),
        concat!("sun", "flower"),
        concat!("front", "yard"),
        concat!("wall", "nut"),
        concat!("向日", "葵"),
        concat!("豌豆", "射手"),
        concat!("僵", "尸"),
        concat!("assets/", "levels/"),
        concat!("../", "assets/"),
        concat!("../", "asset-packs/"),
        concat!("../", "addressables.xml"),
        concat!("battle", "_energy"),
        concat!("5056", "5a53"),
        concat!("5056_", "5a53"),
    ]
    .iter()
    .any(|s| text.contains(s))
}

pub fn sources(files: &Files, denied: &[&str]) -> Result<()> {
    for (path, src) in files {
        if !(repo::engine_path(path)
            || path.starts_with("extensions/")
            || path.starts_with("tools/pipit-"))
        {
            continue;
        }
        for text in [path, src] {
            let normalized = text.replace('\\', "/").to_ascii_lowercase();
            ensure!(
                !host_token(&normalized)
                    && !denied
                        .iter()
                        .any(|s| normalized.contains(&s.to_ascii_lowercase())),
                "forbidden token: business identifier in {path}"
            );
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    kind: String,
    family: Option<String>,
    requires_extensions: Vec<String>,
    release: String,
}

struct Member<'a> {
    package: &'a Package,
    dir: String,
    family: &'a str,
    contract: Contract,
}

type Members<'a> = BTreeMap<&'a str, Member<'a>>;

fn discover<'a>(root: &Path, g: &'a Graph, files: &Files) -> Result<Members<'a>> {
    let root = root.canonicalize()?;
    let mut manifests: BTreeSet<_> = files
        .keys()
        .filter(|s| s.starts_with("extensions/") && s.ends_with("/Cargo.toml"))
        .collect();
    let mut members = Members::new();
    for p in g.values() {
        let name = p.name.as_str();
        let ext = p.manifest_path.starts_with(root.join("extensions"));
        ensure!(ext == candidate(name), "wrong extension manifest {name}");
        if !ext {
            if name == "pipit-engine" {
                ensure!(
                    p.metadata["pipit"]["kind"] == "facade",
                    "missing facade identity"
                );
            } else {
                ensure!(p.metadata["pipit"].is_null(), "misplaced extension {name}");
            }
            continue;
        }
        let manifest = p
            .manifest_path
            .strip_prefix(&root)?
            .to_str()
            .context("non-UTF8 manifest")?
            .replace('\\', "/");
        ensure!(
            manifests.remove(&manifest),
            "extension inventory mismatch: {manifest}"
        );
        let dir = manifest
            .strip_suffix("/Cargo.toml")
            .context("wrong manifest name")?;
        let contract: Contract = serde_json::from_value(p.metadata["pipit"].clone())
            .with_context(|| format!("{name}: invalid [package.metadata.pipit]"))?;
        let parts: Vec<_> = dir.split('/').collect();
        let family = match parts.as_slice() {
            ["extensions", id]
                if *id == name && contract.kind == "extension" && contract.family.is_none() =>
            {
                name
            }
            ["extensions", id, "crates", _]
                if contract.kind == "extension-helper"
                    && contract.family.as_deref() == Some(*id)
                    && name != *id =>
            {
                g.get(*id)
                    .context("unknown extension family")?
                    .name
                    .as_str()
            }
            _ => bail!("{name}: wrong extension location or family: {dir}"),
        };
        ensure!(
            matches!(contract.release.as_str(), "ready" | PENDING)
                && (contract.release == PENDING) == p.publish.as_ref().is_some_and(Vec::is_empty)
                && (name != "pipit-quickjs" || contract.release == "ready"),
            "{name}: inconsistent release and publish policy"
        );
        members.insert(
            name,
            Member {
                package: p,
                dir: dir.into(),
                family,
                contract,
            },
        );
    }
    ensure!(
        manifests.is_empty(),
        "extension inventory mismatch: {manifests:?}"
    );
    for (name, member) in &members {
        ensure!(
            members
                .get(member.family)
                .is_some_and(|owner| owner.family == member.family
                    && owner.contract.release == member.contract.release),
            "{name}: missing or inconsistent family root"
        );
    }
    for path in files
        .keys()
        .filter(|s| s.starts_with("extensions/") && s.matches('/').count() >= 2)
    {
        let family = path.split('/').nth(1).context("missing family")?;
        ensure!(
            members.get(family).is_some_and(|m| m.family == family),
            "unregistered source {path}"
        );
    }
    Ok(members)
}

// Staged callers pass a snapshot root, never the mutable working tree.
pub(super) fn verify_disk(root: &Path, files: &Files) -> Result<()> {
    let base = root.join("extensions");
    if !base.try_exists()? {
        return Ok(());
    }
    let mut pending = vec![base];
    while let Some(dir) = pending.pop() {
        ensure!(!dir.is_symlink(), "linked extensions directory");
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            ensure!(!kind.is_symlink(), "linked extension path {path:?}");
            if kind.is_dir() {
                pending.push(path);
            } else if entry.file_name() == "Cargo.toml" {
                let rel = path
                    .strip_prefix(root)?
                    .to_str()
                    .context("invalid manifest")?
                    .replace('\\', "/");
                ensure!(
                    files.contains_key(&rel),
                    "extension inventory mismatch: {rel}"
                );
            }
        }
    }
    Ok(())
}

fn identities(g: &Graph) -> Result<()> {
    for p in g.values() {
        for dep in &p.dependencies {
            if let Some(path) = &dep.path {
                ensure!(
                    g.get(&dep.name)
                        .is_some_and(|next| next.manifest_path == path.join("Cargo.toml")),
                    "unregistered dependency {} -> {}",
                    p.name,
                    dep.name
                );
            } else {
                ensure!(
                    !g.contains_key(&dep.name) && !candidate(&dep.name),
                    "shadow package {} -> {}",
                    p.name,
                    dep.name
                );
            }
        }
    }
    Ok(())
}

fn diagnostic(fault: Fault, names: &[&str]) -> anyhow::Error {
    let pair = |a: usize, b: usize| format!("{} -> {}", names[a], names[b]);
    match fault {
        Fault::CoreBoundary(a, b) => anyhow::anyhow!("core boundary: {}", pair(a, b)),
        Fault::FacadeBoundary(a, b) => anyhow::anyhow!("facade boundary: {}", pair(a, b)),
        Fault::GraphicsBoundary(a, b) => anyhow::anyhow!("graphics boundary: {}", pair(a, b)),
        Fault::HandleBoundary(i) => anyhow::anyhow!("native handle boundary: {}", names[i]),
        Fault::OfflineBoundary(i) => anyhow::anyhow!("offline shader boundary: {}", names[i]),
        Fault::HostBoundary(a, b) => anyhow::anyhow!("host dependency: {}", pair(a, b)),
        Fault::Pending(a, b) => anyhow::anyhow!("ready depends on blocked package: {}", pair(a, b)),
        Fault::Undeclared(a, b) => anyhow::anyhow!("missing requires_extensions: {}", pair(a, b)),
        Fault::Unused(a, b) => anyhow::anyhow!("unused requires_extensions: {}", pair(a, b)),
        Fault::Cycle(i) => anyhow::anyhow!("dependency cycle blocks {}", names[i]),
        Fault::InvalidIndex => anyhow::anyhow!("invalid package index"),
    }
}

fn offline(g: &Graph, names: &[&str], nodes: &[Node]) -> Result<()> {
    let mut naga = 0;
    let mut encode = 0;
    let mut portable = 0;
    for (i, &name) in names.iter().enumerate() {
        let p = &g[name];
        for d in &p.dependencies {
            if d.name == "naga" {
                naga |= 1 << i;
            }
            if d.name == "pipit-pshd" {
                if d.enables(p, "encode") {
                    encode |= 1 << i;
                }
                if d.enables(p, "portable") {
                    portable |= 1 << i;
                }
            }
        }
    }
    let compiler = names.iter().position(|&name| name == shader::COMPILER);
    let alternate = names.iter().position(|&name| name == "pipit-wgpu");
    arch_contract::offline(nodes, compiler, alternate, naga, encode, portable)
        .map_err(|e| diagnostic(e, names))
}

fn order<'a>(g: &'a Graph, members: &Members<'a>) -> Result<Vec<&'a str>> {
    // Only host *destinations* participate: the host graph and its size are not
    // part of the engine contract. BTree ordering gives a stable tie-breaker.
    let mut keys = BTreeSet::new();
    for p in g
        .values()
        .filter(|p| pipit(&p.name) || tool(&p.name) || members.contains_key(p.name.as_str()))
    {
        keys.insert(p.name.as_str());
        keys.extend(
            p.dependencies
                .iter()
                .filter_map(|d| g.get(&d.name).map(|t| t.name.as_str())),
        );
    }
    ensure!(keys.len() <= LIMIT, "engine graph exceeds {LIMIT} nodes");
    let names: Vec<_> = keys.into_iter().collect();
    let ids: BTreeMap<_, _> = names
        .iter()
        .copied()
        .enumerate()
        .map(|(i, n)| (n, i))
        .collect();
    let mut nodes = Vec::new();
    for (i, &name) in names.iter().enumerate() {
        let p = &g[name];
        let mut node = Node {
            kind: if name == "pipit-engine" {
                Kind::Facade
            } else if pipit(name) || tool(name) {
                Kind::Core
            } else {
                Kind::Host
            },
            release: if p.publish.as_ref().is_some_and(Vec::is_empty) {
                Release::PendingReview
            } else {
                Release::Ready
            },
            family: i,
            dependencies: 0,
            declared: 0,
        };
        if let Some(member) = members.get(name) {
            node.kind = Kind::Extension;
            node.family = ids[member.family];
            for required in &member.contract.requires_extensions {
                ensure!(
                    members
                        .get(required.as_str())
                        .is_some_and(|m| m.family == required && m.family != member.family),
                    "{name}: invalid requires_extensions entry {required}"
                );
                let bit = 1 << ids[required.as_str()];
                ensure!(
                    node.declared & bit == 0,
                    "{name}: duplicate requires_extensions entry {required}"
                );
                node.declared |= bit;
            }
        }
        if node.kind != Kind::Host {
            for d in &p.dependencies {
                if let Some(&id) = ids.get(d.name.as_str()) {
                    node.dependencies |= 1 << id;
                }
            }
        }
        nodes.push(node);
    }
    offline(g, &names, &nodes)?;
    let sorted = validate::<LIMIT>(&nodes).map_err(|e| diagnostic(e, &names))?;
    use arch_contract::GraphicsRole;
    let roles: Vec<_> = names
        .iter()
        .map(|&name| match name {
            "pipit-gpu" => GraphicsRole::Contract,
            "pipit-pshd" => GraphicsRole::Shader,
            "pipit-sdl" => GraphicsRole::Sdl,
            "pipit-wgpu" => GraphicsRole::Alternate,
            "pipit-2d" | "pipit-ui" | "pipit-particles" => GraphicsRole::Consumer,
            _ => GraphicsRole::Other,
        })
        .collect();
    arch_contract::graphics(&nodes, &roles).map_err(|e| diagnostic(e, &names))?;
    for (i, name) in names.iter().enumerate() {
        let p = &g[*name];
        for d in p.dependencies.iter().filter(|d| d.name == graphics::RWH) {
            arch_contract::handles(
                i,
                roles[i],
                d.optional,
                d.isolated_under(p, "window", Some("full")),
            )
            .map_err(|e| diagnostic(e, &names))?;
        }
    }
    // The quotient must be acyclic even when different helpers own the two
    // directions and there is no package-level cycle. Declarations are exact.
    let mut families = nodes.clone();
    for node in &mut families {
        node.dependencies = 0;
        node.declared = 0;
    }
    for node in &nodes {
        let root = &mut families[node.family];
        root.dependencies |= node.declared;
        root.declared |= node.declared;
    }
    validate::<LIMIT>(&families)
        .map_err(|e| diagnostic(e, &names))
        .context("extension family graph")?;
    Ok(sorted[..nodes.len()]
        .iter()
        .map(|&i| names[i])
        .filter(|n| members.contains_key(n))
        .collect())
}

impl Member<'_> {
    fn policy(&self) -> Policy<'_> {
        Policy {
            dir: &self.dir,

            pending: (self.contract.release == PENDING).then_some(PENDING),
            edge,
        }
    }
}

pub fn inventory(root: &Path, g: &Graph, files: &Files) -> Result<()> {
    sources(files, &[])?;
    let members = discover(root, g, files)?;
    identities(g)?;
    let sorted = order(g, &members)?;
    for name in sorted {
        let member = &members[name];
        capabilities::check(member.package)?;
        member.policy().publishable(member.package, g, files)?;
    }
    Ok(())
}

pub fn ownership(root: &Path, g: &Graph, files: &Files) -> Result<()> {
    let members = discover(root, g, files)?;
    for (&group, _) in members.iter().filter(|(n, m)| **n == m.family) {
        let prefix = format!("extensions/{group}/");
        let packages = members
            .values()
            .filter(|m| m.family == group)
            .map(|m| (m.package, m.dir.clone()));
        guards::ownership(files, packages, |p| p.starts_with(&prefix))?;
    }
    Ok(())
}

pub fn package_lists(g: &Graph, files: &Files) -> Result<()> {
    let members = discover(Path::new("."), g, files)?;
    for name in order(g, &members)? {
        members[name].policy().package_list(name, files)?;
    }
    let families = members.iter().filter(|(n, m)| **n == m.family).count();
    println!(
        "{} extension manifests checked in {families} families",
        members.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests;
