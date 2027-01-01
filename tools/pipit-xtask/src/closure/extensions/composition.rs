//! Permission to import a family never grants its device or codec capabilities.
use super::*;
use std::borrow::Cow;

// Only these owners and selections may resolve a sensitive dependency. In
// particular a helper's local exclusion list is never a capability grant.
pub(super) fn denied_capability(name: &str, flags: &str, dep: &str, enabled: &str) -> bool {
    use engine::standalone::exact;
    let wants = |f| wants(flags, f);
    let sdl = wants("sdl");
    let vm = wants("build") || wants("runtime") || wants("serde");
    let allowed = match dep {
        "image" | "png" | "zune-jpeg" => match name {
            "pipit-particles" => dep == "png" || dep == "image" && exact(enabled, "png"),
            "pipit-addressables" => {
                (wants("build") || wants("pack") || wants("native-runtime"))
                    && (dep != "image" || exact(enabled, "jpeg,png"))
            }
            _ => false,
        },
        "basis-universal" | "basis-universal-sys" => {
            name == "pipit-addressables" && wants("build") && exact(enabled, "")
        }
        "lewton" | "ogg" => {
            name == "pipit-audio"
                && wants("vorbis")
                && exact(enabled, if dep == "lewton" { "default,ogg" } else { "" })
        }
        "quickjs-oxide" => name == "pipit-quickjs" && vm && exact(enabled, ""),
        "quickjs-oxide-core" => {
            name == "pipit-quickjs" && vm && exact(enabled, "default,image-encode")
        }
        "quickjs-oxide-regexp" => name == "pipit-quickjs" && vm && exact(enabled, "default"),
        "rusqlite" | "libsqlite3-sys" => name == "pipit-save" && wants("storage"),

        "cc" => match name {
            "pipit-addressables" => true,
            "pipit-save" => wants("storage"),
            "pipit-quickjs" => vm || wants("checksum"),
            "pipit-ui" => sdl || wants("ttf"),
            "pipit-audio" | "pipit-particles" => sdl,
            _ => false,
        },
        "pipit-sdl" => match name {
            "pipit-audio" => exact(enabled, if sdl { "audio" } else { "" }),
            "pipit-ui" | "pipit-particles" => sdl && exact(enabled, "gpu"),
            _ => false,
        },
        "pipit-wgpu" | "raw-window-handle" => false,
        "pipit-gpu" | "pipit-pshd" => {
            (name == "pipit-audio"
                || (sdl || wants("gpu")) && listed("pipit-ui pipit-particles", name))
                && exact(enabled, "")
        }
        _ => {
            return crate::shader::restricted(dep)
                || arch::extensions::host_token(dep)
                || listed(
                    "pipit-engine pipit-shaderc metal sdl3-sys cpal alsa alsa-sys coreaudio-sys ash rodio winit pipit-flow",
                    dep,
                )
                || dep.starts_with("objc")
                || dep.starts_with("wgpu")
                || dep.ends_with("_sys");
        }
    };
    !allowed
}

fn family(p: &arch::Package) -> &str {
    p.metadata["pipit"]["family"].as_str().unwrap_or(&p.name)
}

/// Selection on the same snapshot as the extension inventory. Standalone
/// callers (e.g. host self-tests) must audit the graph before any pruning.
pub struct Selection<'a> {
    pub(super) root: &'a Path,
    pub(super) graph: &'a Graph,
    pub(super) target: &'a str,
}

impl<'a> Selection<'a> {
    pub fn checkout(root: &'a Path, graph: &'a Graph, target: &'a str) -> Result<Self> {
        let base = root.canonicalize()?;
        let mut files = repo::Files::new();
        for package in graph.values().filter(|p| candidate(&p.name)) {
            let dir = package
                .manifest_path
                .parent()
                .context("missing package directory")?;
            for file in ["Cargo.toml", "README.md", "LICENSE"] {
                let path = dir.join(file);
                if path.try_exists()? {
                    let rel = path
                        .strip_prefix(&base)?
                        .to_str()
                        .context("invalid extension path")?;
                    files.insert(rel.replace('\\', "/"), fs::read_to_string(path)?);
                }
            }
        }
        Self::audited(root, graph, target, &files)
    }

    pub fn audited(
        root: &'a Path,
        graph: &'a Graph,
        target: &'a str,
        files: &repo::Files,
    ) -> Result<Self> {
        arch::extensions::inventory(root, graph, files)?;
        Ok(Self {
            root,
            graph,
            target,
        })
    }

    // Inventory already checked declarations on the package that owns each
    // edge. Only follow selected family members, never a peer's own subtree.
    fn peers(
        &self,
        root: &'a arch::Package,
        packages: &BTreeSet<&str>,
        dev: bool,
    ) -> Result<Vec<&'a str>> {
        let mut pending = vec![root];
        let mut seen = BTreeSet::new();
        let mut peers = BTreeSet::new();
        while let Some(p) = pending.pop() {
            if !seen.insert(&p.name) {
                continue;
            }
            for d in &p.dependencies {
                // Cargo includes normal and build edges transitively, dev only at the root.
                if d.dev() && (!dev || p.name != root.name)
                    || !candidate(&d.name)
                    || !packages.contains(d.name.as_str())
                {
                    continue;
                }
                let next = self.graph.get(&d.name).context("missing peer")?;
                if family(next) == family(root) {
                    pending.push(next);
                } else {
                    peers.insert(next.name.as_str());
                }
            }
        }
        Ok(peers.into_iter().collect())
    }

    /// Check capabilities on the full resolution, then return the audited
    /// per-package view so negative tests can mutate it without re-resolving.
    pub fn validate<'r>(
        &self,
        name: &str,
        flags: &str,
        rows: &'r str,
        dev: bool,
    ) -> Result<Cow<'r, str>> {
        self.validate_with(name, flags, rows, dev, |prune| {
            engine::selected_tree(self.root, name, flags, self.target, dev, prune)
        })
    }

    /// A composition host must prune in its own resolution (same unified flags).
    pub fn validate_with<'r>(
        &self,
        name: &str,
        flags: &str,
        rows: &'r str,
        dev: bool,
        local_tree: impl FnOnce(&[&str]) -> Result<String>,
    ) -> Result<Cow<'r, str>> {
        let p = self.graph.get(name).context("missing extension")?;
        let packages = engine::audit(name, self.target, rows, |dep, enabled| {
            denied_capability(name, flags, dep, enabled)
        })?;
        if dev && listed("pipit-physics pipit-save", name) {
            engine::headless_budget(rows)?;
        }
        // Mod's protocol peer is mandatory: audit the complete tree, without pruning it.
        if name == "pipit-mod" {
            validate_tree(name, flags, self.target, rows, dev)?;
            return Ok(Cow::Borrowed(rows));
        }
        let specialized = listed("pipit-css pipit-ui-macros", name)
            || standalone::CASES
                .iter()
                .chain(headless::CASES)
                .any(|(n, _)| *n == name);
        let mut local = Cow::Borrowed(rows);
        if specialized {
            let peers = self.peers(p, &packages, dev)?;
            if !peers.is_empty() {
                local = Cow::Owned(local_tree(&peers)?);
            }
            validate_tree(name, flags, self.target, &local, dev)?;
        }
        Ok(local)
    }
}
