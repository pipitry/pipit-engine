//! Validate declared edges (including aliases, dormant targets and dev cycles),
//! then check independently resolved feature sets in closure.rs.
use crate::*;
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Clone, Deserialize, Default)]
pub struct Package {
    pub name: String,
    pub manifest_path: PathBuf,
    pub version: String,
    pub edition: String,
    pub rust_version: Option<String>,
    pub description: Option<String>,
    pub repository: Option<String>,
    pub license: Option<String>,
    pub license_file: Option<String>,
    pub readme: Option<String>,
    pub publish: Option<Vec<String>>,
    pub metadata: serde_json::Value,
    pub features: BTreeMap<String, Vec<String>>,
    pub dependencies: Vec<Dep>,
    pub targets: Vec<Target>,
}
#[derive(Clone, Deserialize)]
pub struct Target {
    pub src_path: PathBuf,
    pub kind: Vec<String>,
}
#[derive(Clone, Deserialize, Default)]
pub struct Dep {
    pub name: String,
    pub rename: Option<String>,
    pub kind: Option<String>,
    pub target: Option<String>,
    pub path: Option<PathBuf>,
    pub source: Option<String>,
    pub registry: Option<String>,
    pub req: String,
    pub optional: bool,
    pub uses_default_features: bool,
    pub features: Vec<String>,
}
pub type Graph = BTreeMap<String, Package>;

#[cfg(test)]
fn workspace_graph() -> &'static Graph {
    static GRAPH: OnceLock<Graph> = OnceLock::new();
    GRAPH.get_or_init(|| metadata(Path::new("../..")).unwrap())
}

#[derive(Default)]
pub struct TargetRoots {
    pub paths: BTreeSet<String>,
    // Optional graph-only sources, never members of the audited inventory.
    pub additional: Files,
}

impl<const N: usize> From<[String; N]> for TargetRoots {
    fn from(paths: [String; N]) -> Self {
        Self {
            paths: paths.into(),
            ..Self::default()
        }
    }
}

// Use Cargo's actual discovery and manifest overrides, including targets with
// required features. In staged mode `root` is the very same index snapshot
// used for metadata, never the caller's checkout.
pub fn target_roots(g: &Graph, root: &Path, additional: Files) -> Result<TargetRoots> {
    let root = root.canonicalize()?;
    let paths = g
        .values()
        .flat_map(|p| &p.targets)
        .filter(|t| !t.kind.iter().any(|kind| listed("test bench example", kind)))
        .map(|t| {
            let rel = t.src_path.strip_prefix(&root).context("external target")?;
            let path = guards::normalize(
                &rel.to_str()
                    .context("invalid target path")?
                    .replace('\\', "/"),
            );
            ensure!(!path.starts_with("../"), "external target: {path}");
            Ok(path)
        })
        .collect::<Result<_>>()?;
    Ok(TargetRoots { paths, additional })
}

pub fn metadata(root: &Path) -> Result<Graph> {
    #[derive(Deserialize)]
    struct Metadata {
        packages: Vec<Package>,
    }
    let json = output(driver().current_dir(root).args([
        "metadata",
        "--locked",
        "--offline",
        "--no-deps",
        "--format-version=1",
    ]))?;
    let result: Metadata = serde_json::from_str(&json)?;
    let root = root.canonicalize()?;
    let mut graph = Graph::new();
    for package in result.packages {
        let name = package.name.clone();

        if pipit(&name) || tool(&name) {
            let dir = if tool(&name) { "tools" } else { "crates" };
            ensure!(
                package.manifest_path == root.join(dir).join(&name).join("Cargo.toml"),
                "wrong manifest for {name}"
            );
        }
        ensure!(
            graph.insert(name.clone(), package).is_none(),
            "duplicate package {name}"
        );
    }
    Ok(graph)
}
pub fn pipit(name: &str) -> bool {
    publish::ENGINES.contains(&name)
}
pub fn tool(name: &str) -> bool {
    matches!(name, "pipit-xtask" | "pipit-shaderc")
}
pub fn listed(list: &str, name: &str) -> bool {
    list.split_ascii_whitespace().any(|s| s == name)
}
pub fn banned(n: &str) -> bool {
    crate::retirement::retired(n)
        || listed(
            "mlua mlua-sys mlua_derive luau0-src luau-sys lua-src luajit-src rlua",
            n,
        )
}
// Transitive lower layers, not a mirror of actual manifest dependencies.
fn lower(owner: &str) -> &'static str {
    match owner {
        "pipit-full" => "pipit-core pipit-headless pipit-pshd pipit-sdl pipit-gpu pipit-wgpu",
        "pipit-2d" => "pipit-core pipit-sdl pipit-gpu",
        "pipit-gpu" | "pipit-shaderc" => "pipit-pshd",
        "pipit-wgpu" => "pipit-gpu pipit-pshd",
        "pipit-sdl" => "pipit-gpu pipit-pshd",
        "pipit-window" => "pipit-sdl",
        "pipit-headless" => "pipit-core pipit-ecs",

        _ => "",
    }
}
fn allowed(owner: &str, name: &str) -> bool {
    lower(owner)
        .split_ascii_whitespace()
        .any(|n| n == name || allowed(n, name))
}
impl Dep {
    pub fn dev(&self) -> bool {
        self.kind.as_deref() == Some("dev")
    }
    pub fn alias(&self) -> &str {
        self.rename.as_deref().unwrap_or(&self.name)
    }
    pub fn forwarded<'a>(&'a self, p: &'a Package) -> impl Iterator<Item = (&'a str, &'a str)> {
        p.features.iter().flat_map(move |(from, entries)| {
            entries.iter().filter_map(move |e| {
                let (alias, flag) = e.split_once('/')?;
                (alias.trim_end_matches('?') == self.alias()).then_some((from.as_str(), flag))
            })
        })
    }
    pub fn enables(&self, p: &Package, flag: &str) -> bool {
        self.features.iter().any(|f| f == flag) || self.forwarded(p).any(|(_, f)| f == flag)
    }
    pub fn isolated(&self, p: &Package, gate: &str) -> bool {
        self.isolated_under(p, gate, None)
    }
    pub fn isolated_under(&self, p: &Package, gate: &str, parent: Option<&str>) -> bool {
        let dep = format!("dep:{}", self.alias());
        self.optional
            && p.features.get(gate).is_some_and(|v| v.contains(&dep))
            && p.features.iter().all(|(k, v)| {
                k == gate
                    || !v.iter().any(|e| {
                        (e == gate && Some(k.as_str()) != parent)
                            || e == &dep
                            || e == self.alias()
                            || e.split_once('/')
                                .is_some_and(|(a, _)| a.trim_end_matches('?') == self.alias())
                    })
            })
    }
}
fn common_edge(p: &Package, d: &Dep) -> bool {
    !extensions::host_token(&d.name)
        && !extensions::host_token(d.alias())
        && (!banned(&d.name) || shader::edge(p, d) || graphics::edge(p, d))
        && (d.name != "pipit-pshd"
            || !(d.enables(p, "encode") || d.enables(p, "portable"))
            || shader::edge(p, d)
            || graphics::edge(p, d))
        && !d.forwarded(p).any(|(gate, f)| {
            banned(f)
                && !(p.name == "pipit-engine"
                    && d.name == "pipit-full"
                    && gate == f
                    && matches!(f, "wgpu" | "wgpu-native"))
        })
}

pub fn edge(p: &Package, d: &Dep) -> bool {
    let (o, n) = (p.name.as_str(), d.name.as_str());
    if o == "pipit-engine" {
        return common_edge(p, d) && facade::edge(p, d);
    }
    if !common_edge(p, d)
        || p.name != "pipit-wgpu" && !transition::valid(p, d)
        || (d.path.is_some() || n == "pipit" || n.starts_with("pipit-")) && !allowed(o, n)
    {
        return false;
    }
    match o {
        "pipit-full" if n == "pipit-wgpu" => {
            return transition::optional_graphics(p, d, "wgpu", "wgpu-native");
        }
        "pipit-full" if n == "pipit-gpu" => {
            return transition::optional_graphics(p, d, "gpu", "wgpu");
        }
        "pipit-full" => {
            return d.kind.is_none()
                && d.target.is_none()
                && !d.optional
                && listed(lower(o), n)
                && !d.uses_default_features
                && d.features.is_empty();
        }
        "pipit-2d" if n == "pipit-sdl" => {
            return d.kind.is_none()
                && d.isolated(p, "sdl")
                && !d.uses_default_features
                && d.target.is_none()
                && p.features["sdl"].len() == 2
                && p.features["sdl"].iter().any(|f| f == "gpu")
                && d.features.len() == 2
                && ["gpu", "window"]
                    .iter()
                    .all(|f| d.features.iter().any(|s| s == f))
                && d.forwarded(p).next().is_none();
        }
        "pipit-2d" if n == "pipit-gpu" => return transition::optional_graphics(p, d, "gpu", "sdl"),
        "pipit-2d" if n == "pipit-pshd" => return false,
        "pipit-pshd" => return false,
        "pipit-gpu" => return n == "pipit-pshd" && transition::contract_edge(p, d),
        "pipit-wgpu" => return graphics::edge(p, d),
        "pipit-shaderc" => return shader::edge(p, d) || d.kind.is_none() && n == "serde_json",
        "pipit-sdl" => {
            return match n {
                graphics::RWH => graphics::edge(p, d),
                "pipit-gpu" => transition::contract_edge(p, d),
                "pipit-pshd" => {
                    d.kind.is_none()
                        && !d.optional
                        && !d.uses_default_features
                        && d.features.is_empty()
                        && d.forwarded(p).next().is_none()
                }
                "cc" => {
                    d.kind.as_deref() == Some("build") && d.optional && !d.uses_default_features
                }
                _ => false,
            };
        }
        "pipit-window" => return host_edge(p, d),
        "pipit-core" if !d.dev() => return false,
        "pipit-ecs" | "pipit-headless" if d.dev() => {
            return listed("trybuild allocation-counter", n);
        }
        "pipit-ecs" => return false,
        "pipit-headless" => return d.kind.is_none() && listed("pipit-core pipit-ecs", n),
        _ => {}
    }
    if listed("pipit-core pipit-playback pipit-flow", o)
        && (n.starts_with("bevy") || listed("wgpu winit rodio rusqlite", n))
    {
        return false;
    }
    n != "pipit-flow"
}

fn host_edge(p: &Package, d: &Dep) -> bool {
    if d.kind.is_some() {
        return false;
    }
    if d.name == "pipit-sdl" {
        let subsystem = "window";
        return !d.optional
            && !d.uses_default_features
            && d.features.is_empty()
            && d.forwarded(p).eq([("sdl", subsystem)]);
    }
    false
}
pub mod extensions;
mod facade;
pub mod publish;
mod transition;
pub use publish::{inventory, publish};

pub fn isolation(files: &Files, g: &Graph, denied: &[&str]) -> Result<()> {
    let packages = g
        .values()
        .filter(|p| pipit(&p.name) || tool(&p.name))
        .map(|p| {
            let dir = if tool(&p.name) { "tools" } else { "crates" };
            (p, format!("{dir}/{}", p.name))
        });
    guards::ownership(files, packages, repo::engine_path)?;
    extensions::sources(files, denied)?;
    let clean = |s: &str| {
        !extensions::host_token(s)
            && !denied
                .iter()
                .any(|t| s.to_ascii_lowercase().contains(&t.to_ascii_lowercase()))
    };
    for (path, src) in files.iter().filter(|(p, _)| repo::engine_path(p)) {
        ensure!(clean(path) && clean(src), "forbidden token in {path}");
        if path.starts_with("crates/pipit-ecs/")
            || path.starts_with("crates/pipit-headless/")
            || path.starts_with("crates/pipit-gpu/")
        {
            ensure!(
                !src.to_ascii_lowercase().contains("bevy_"),
                "{path}: framework reference"
            );
            if path.ends_with(".rs") {
                ensure!(
                    !re!(r"\b(?:extern|unsafe)\b").is_match(&source::masked(src, None)),
                    "{path}: native boundary in safe-only crate"
                );
            }
        }
        if path.ends_with("Cargo.toml") {
            check_tables(path, &toml::from_str(src)?)?;
        }
    }
    for p in g.values().filter(|p| pipit(&p.name) || tool(&p.name)) {
        if matches!(
            p.name.as_str(),
            "pipit-ecs"
                | "pipit-full"
                | "pipit-headless"
                | "pipit-pshd"
                | "pipit-gpu"
                | "pipit-shaderc"
                | "pipit-window"
        ) {
            ensure!(
                p.targets
                    .iter()
                    .all(|t| !t.kind.iter().any(|k| k == "custom-build")),
                "{}: native build script",
                p.name
            );
        }
        if p.name == "pipit-full" {
            transition::full_inventory(p)?;
        }
        if p.name == "pipit-gpu" {
            ensure!(
                p.dependencies.len() == 1 && p.features.len() == 1,
                "pipit-gpu: expected just the shader model and empty defaults"
            );
        }
        if pipit(&p.name) {
            ensure!(
                p.features.get("default").is_some_and(Vec::is_empty),
                "{} [default]: empty defaults required",
                p.name
            );
        }
        for field in [
            &p.repository,
            &p.description,
            &p.license,
            &p.license_file,
            &p.readme,
        ]
        .into_iter()
        .flatten()
        {
            ensure!(clean(field), "{}: forbidden package metadata", p.name);
        }
        ensure!(
            clean(&p.metadata.to_string()) && clean(&serde_json::to_string(&p.features)?),
            "{}: forbidden metadata",
            p.name
        );
        for d in &p.dependencies {
            ensure!(
                clean(&d.name)
                    && clean(d.alias())
                    && [&d.source, &d.registry, &d.target]
                        .into_iter()
                        .flatten()
                        .all(|s| clean(s))
                    && d.features
                        .iter()
                        .all(|s| clean(s) && (!banned(s) || graphics::edge(p, d)))
                    && edge(p, d),
                "forbidden dependency {} -> {}",
                p.name,
                d.name
            );
            if let Some(dir) = &d.path {
                ensure!(
                    (pipit(&d.name) || p.name == "pipit-engine" && extensions::candidate(&d.name))
                        && g.get(&d.name)
                            .is_some_and(|p| p.manifest_path == dir.join("Cargo.toml")),
                    "{}: external path dependency {}",
                    p.name,
                    d.name
                );
            }
        }
    }
    Ok(())
}
pub fn check(
    files: &Files,
    g: &Graph,
    root: &Path,
    denied: &[&str],
    additional: Files,
) -> Result<TargetRoots> {
    inventory(g, files)?;
    isolation(files, g, denied)?;
    extensions::sources(&additional, denied)?;
    extensions::verify_disk(root, files)?;
    extensions::inventory(root, g, files)?;
    extensions::ownership(root, g, files)?;
    let roots = target_roots(g, root, additional)?;
    render::check(files, &roots)?;
    closure::check(root, denied)?;
    if g.keys().any(|n| extensions::candidate(n)) {
        closure::extensions::check(root, denied, g)?;
    }
    Ok(roots)
}
pub fn check_tables(path: &str, t: &toml::Value) -> Result<()> {
    if path == "crates/pipit-wgpu/Cargo.toml" {
        let deps = t
            .get("dependencies")
            .and_then(toml::Value::as_table)
            .context("missing wgpu dependencies")?;
        for (alias, spec) in deps {
            ensure!(
                spec.get("package").is_none(),
                "wgpu dependency rename: {alias}"
            );
            ensure!(
                spec.get("optional").is_none(),
                "optional wgpu dependency: {alias}"
            );
            if alias == "wgpu"
                && let Some(flags) = spec.get("features")
            {
                let flag = flags
                    .as_array()
                    .and_then(|v| v.first())
                    .and_then(toml::Value::as_str)
                    .unwrap_or("invalid list");
                bail!("wgpu features must be inherited: {flag}");
            }
        }
        ensure!(
            deps.len() == 6
                && [
                    graphics::RWH,
                    "wgpu",
                    "pollster",
                    "naga",
                    "pipit-gpu",
                    "pipit-pshd"
                ]
                .iter()
                .all(|name| deps.contains_key(*name))
                && ["target", "dev-dependencies", "build-dependencies"]
                    .iter()
                    .all(|key| t.get(key).is_none()),
            "wgpu requires exactly its six owned normal dependencies"
        );
    }
    if path == "crates/pipit-gpu/Cargo.toml" {
        let deps = t
            .get("dependencies")
            .and_then(toml::Value::as_table)
            .context("missing contract dependency")?;
        ensure!(
            deps.len() == 1
                && deps
                    .get("pipit-pshd")
                    .and_then(toml::Value::as_table)
                    .is_some_and(|spec| spec.len() == 1
                        && spec.get("workspace").and_then(toml::Value::as_bool) == Some(true))
                && ["target", "dev-dependencies", "build-dependencies"]
                    .iter()
                    .all(|k| t.get(k).is_none()),
            "{path}: only the workspace shader reader is permitted"
        );
    }
    tables_with(path, t, banned)
}
pub fn tables_with(path: &str, t: &toml::Value, banned: fn(&str) -> bool) -> Result<()> {
    if path == "crates/pipit-sdl/Cargo.toml" {
        graphics::sdl_features(t)?;
    }
    let mut readers = BTreeSet::from(["pipit-pshd"]);
    shader::reader_aliases(t, &mut readers);
    if let Some(features) = t.get("features").and_then(toml::Value::as_table) {
        for entry in features
            .values()
            .filter_map(toml::Value::as_array)
            .flatten()
        {
            if let Some((dep, flag)) = entry.as_str().and_then(|s| s.split_once('/')) {
                ensure!(
                    (!banned(flag)
                        || path == "crates/pipit-engine/Cargo.toml"
                            && dep == "pipit-full?"
                            && matches!(flag, "wgpu" | "wgpu-native"))
                        && !(readers.contains(dep.trim_end_matches('?'))
                            && matches!(flag, "encode" | "portable")),
                    "{path}: forbidden forwarded feature {flag}"
                );
            }
        }
    }
    tables(path, t, banned, "package")
}
fn tables(path: &str, t: &toml::Value, banned: fn(&str) -> bool, table: &str) -> Result<()> {
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(deps) = t.get(key).and_then(toml::Value::as_table) {
            for (alias, spec) in deps {
                let name = spec
                    .get("package")
                    .and_then(toml::Value::as_str)
                    .unwrap_or(alias);
                if name == alias
                    && (shader::declaration(path, table, key, name, spec)
                        || graphics::declaration(path, table, key, name, spec))
                {
                    continue;
                }
                ensure!(
                    !banned(name) && !shader::restricted(name) && name != "pipit-shaderc",
                    "{path}: forbidden {name}"
                );
                if let Some(flags) = spec.get("features").and_then(toml::Value::as_array) {
                    for flag in flags.iter().filter_map(toml::Value::as_str) {
                        ensure!(
                            !banned(flag)
                                && !(name == "wgpu" && flag == "gles")
                                && !(name == "pipit-pshd" && matches!(flag, "encode" | "portable")),
                            "{path}: forbidden feature {flag}"
                        );
                    }
                }
            }
        }
    }
    if let Some(ws) = t.get("workspace") {
        tables(path, ws, banned, "workspace")?;
    }
    if let Some(targets) = t.get("target").and_then(toml::Value::as_table) {
        for cfg in targets.values() {
            tables(path, cfg, banned, "target")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod matrix_tests;
