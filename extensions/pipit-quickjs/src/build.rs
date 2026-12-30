//! Offline, bounded, static ES module graph construction.
use crate::{Bundle, BundleManifest, JsError, ModuleRecord, bundle, engine, names};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

pub type BuildError = JsError;
/// Classic scripts only. Images target the matching Oxide core image loader,
/// not the high-level module API or the PJS1 wire format.
pub use quickjs_oxide::engine::api::image::compile_script_image;

#[derive(Clone, Debug)]
pub struct BuildOptions {
    pub max_source_bytes: usize,
    pub external_modules: BTreeSet<String>,
    pub metadata: BTreeMap<String, String>,
}
impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            max_source_bytes: 4 << 20,
            external_modules: BTreeSet::new(),
            metadata: BTreeMap::new(),
        }
    }
}

pub struct BundleBuilder {
    root: PathBuf,
    options: BuildOptions,
}
impl BundleBuilder {
    pub fn new(root: impl Into<PathBuf>, options: BuildOptions) -> Self {
        Self {
            root: root.into(),
            options,
        }
    }
    pub fn build(&self, entry: &str) -> Result<Bundle, BuildError> {
        build_bundle(&self.root, entry, &self.options)
    }
}

fn read(root: &Path, name: &str, remaining: &mut usize) -> Result<String, BuildError> {
    let io = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => JsError::MissingModule(name.into()),
        _ => JsError::InvalidBundle(format!("{name}: {e}")),
    };
    let path = root.join(name).canonicalize().map_err(io)?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(JsError::ForbiddenImport(name.into()));
    }
    let mut source = String::new();
    File::open(path)
        .map_err(io)?
        .take(*remaining as u64 + 1)
        .read_to_string(&mut source)
        .map_err(io)?;
    *remaining = remaining
        .checked_sub(source.len())
        .ok_or_else(|| JsError::InvalidBundle(format!("{name}: source size limit")))?;
    Ok(source.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Follow static imports and re-exports, including cycles, without running the source.
pub fn build_bundle(
    entry_dir: impl AsRef<Path>,
    entry_module: &str,
    options: &BuildOptions,
) -> Result<Bundle, BuildError> {
    build_graph(entry_dir.as_ref(), entry_module, options, None)
}

/// Compile a synthetic root so multiple entrypoints share one module cache.
pub fn build_entries(
    root: &Path,
    entries: &BTreeSet<String>,
    options: &BuildOptions,
) -> Result<Bundle, BuildError> {
    if entries.is_empty() || entries.iter().any(|e| !names::local(e)) {
        return Err(JsError::InvalidBundle("invalid entrypoints".into()));
    }
    let source = entries
        .iter()
        .map(|e| format!("import './{e}';\n"))
        .collect::<String>();
    build_graph(root, ".entry.js", options, Some(source))
}

/// Recompile an untrusted source graph without executing its module bodies.
pub fn verify_sources(bundle: &Bundle) -> Result<(), BuildError> {
    bundle.verify()?;
    for (name, record) in &bundle.manifest().modules {
        if engine::requests(name, &record.source)? != record.dependencies {
            return Err(JsError::InvalidBundle(name.clone()));
        }
    }
    Ok(())
}
fn build_graph(
    entry_dir: &Path,
    entry_module: &str,
    options: &BuildOptions,
    mut generated: Option<String>,
) -> Result<Bundle, BuildError> {
    let entry = entry_module.strip_prefix("./").unwrap_or(entry_module);
    if !names::local(entry) {
        return Err(JsError::ForbiddenImport(entry_module.into()));
    }
    let root = fs::canonicalize(entry_dir).map_err(|e| JsError::InvalidBundle(e.to_string()))?;
    let mut remaining = options.max_source_bytes.min(bundle::MAX_BYTES);
    let mut pending = BTreeSet::from([entry.to_string()]);
    let mut modules = BTreeMap::new();
    while let Some(name) = pending.pop_first() {
        let source = if let Some(src) = generated.take() {
            remaining = remaining
                .checked_sub(src.len())
                .ok_or(JsError::MemoryLimit)?;
            src
        } else {
            read(&root, &name, &mut remaining)?
        };
        let dependencies = engine::requests(&name, &source)?;
        for request in &dependencies {
            let target = names::resolve(&name, request)?;
            if names::virtual_name(&target) {
                if !options.external_modules.contains(&target) {
                    return Err(JsError::ForbiddenImport(target));
                }
            } else if target != name && !modules.contains_key(&target) {
                pending.insert(target);
            }
        }
        modules.insert(
            name,
            ModuleRecord {
                source,
                dependencies,
            },
        );
        if modules.len() + pending.len() > bundle::MAX_MODULES {
            return Err(JsError::InvalidBundle("too many modules".into()));
        }
    }
    Bundle::seal(BundleManifest {
        entry: entry.into(),
        metadata: options.metadata.clone(),
        modules,
    })
}
