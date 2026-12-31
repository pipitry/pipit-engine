//! Resolve each extension in isolation, without workspace feature unification.
use crate::{
    arch::{Graph, extensions::candidate, listed},
    closure::{self as engine, ANDROID, IOS, reject_tokens, tree, wants},
    *,
};
mod composition;
pub use composition::Selection;
mod headless;
pub mod standalone;
fn forbidden(dev: bool, name: &str, flags: &str, dep: &str, enabled: &str) -> bool {
    if dev && headless::test_dependency(name, dep) {
        return false;
    }

    if let Some(bad) = headless::forbidden(dev, name, flags, dep, enabled) {
        return bad;
    }
    if let Some(bad) = standalone::forbidden(name, flags, dep, enabled) {
        return bad;
    }
    let has = |flag: &str| enabled.split([',', ' ']).any(|s| s == flag);
    let wants = |s: &str| wants(flags, s);
    match name {
        "pipit-css" | "pipit-ui-macros" => {
            dep.starts_with("bevy")
                || listed(
                    "pipit-engine pipit-2d pipit-window pipit-physics pipit-save pipit-addressables pipit-particles pipit-audio",
                    dep,
                )
                || dep == "pipit-ui"
                || name == "pipit-css" && dep == "pipit-ui-macros"
        }
        "pipit-save" if dep == name => has("storage") != wants("storage"),
        "pipit-save" => !wants("storage") || !listed(SAVE, dep) && !listed(SERDE, dep),
        "pipit-physics" => {
            !listed("pipit-physics pipit-core pipit-ecs", dep) && !listed(SERDE, dep)
        }
        _ => true,
    }
}
pub fn validate(name: &str, flags: &str, target: &str, tree: &str) -> Result<()> {
    validate_tree(name, flags, target, tree, false)
}
pub fn validate_tree(name: &str, flags: &str, target: &str, tree: &str, dev: bool) -> Result<()> {
    let wants = |f| wants(flags, f);
    let packages = engine::audit(name, target, tree, |dep, enabled| {
        composition::denied_capability(name, flags, dep, enabled)
            || forbidden(dev, name, flags, dep, enabled)
            || (dep == "pipit-addressables"
                && enabled.split([',', ' ']).any(|f| f == "build")
                && !(name == dep && wants("build")))
    })?;
    standalone::required(name, flags, &packages)?;
    headless::required(name, flags, &packages)?;
    if name == "pipit-save" && wants("storage") {
        for dep in [
            "rusqlite",
            "libsqlite3-sys",
            "blake3",
            "serde",
            "serde_json",
        ] {
            ensure!(packages.contains(dep), "storage: missing {dep}");
        }
    }
    Ok(())
}
fn case(
    root: &Path,
    name: &str,
    features: &str,
    target: &str,
    denied: &[&str],
    graph: &Graph,
) -> Result<()> {
    let resolved = tree(root, name, features, target)?;
    reject_tokens(&resolved, denied)?;
    composition::Selection {
        root,
        graph,
        target,
    }
    .validate(name, features, &resolved, false)
    .map(drop)
    .with_context(|| format!("{name} [{features}] {target}"))
}
const PARTICLES: [&str; 5] = ["gpu", "", "sdl", "default", "default,sdl"];
pub fn particles(root: &Path, denied: &[&str]) -> Result<()> {
    let graph = arch::metadata(root)?;
    let selected = Selection::checkout(root, &graph, "")?;
    parallel_each(&PARTICLES, |flags| {
        let rows = tree(root, "pipit-particles", flags, "")?;
        reject_tokens(&rows, denied)?;
        selected
            .validate("pipit-particles", flags, &rows, false)
            .map(drop)
    })
}
pub fn matrix() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut cases = vec![];
    for name in [
        "pipit-physics",
        "pipit-save",
        "pipit-css",
        "pipit-ui-macros",
    ] {
        for flags in ["", "default"] {
            cases.push((name, flags, ""));
        }
    }
    for target in [IOS, ANDROID] {
        for (name, flags) in [
            ("pipit-save", "storage"),
            ("pipit-audio", "sdl,vorbis"),
            ("pipit-addressables", "native-runtime"),
            ("pipit-particles", "sdl"),
        ] {
            cases.push((name, flags, target));
        }
    }
    cases
}
const SERDE: &str = "serde serde_core serde_derive proc-macro2 quote syn unicode-ident";
const SAVE: &str = "pipit-save serde_json itoa memchr zmij arrayvec bitflags blake3
    bumpalo cc cfg-if constant_time_eq cpufeatures fallible-iterator fallible-streaming-iterator
    find-msvc-tools foldhash hashbrown hashlink js-sys libc libsqlite3-sys once_cell pkg-config
    rsqlite-vfs rusqlite rustversion shlex smallvec sqlite-wasm-rs thiserror thiserror-impl vcpkg
    wasm-bindgen wasm-bindgen-macro wasm-bindgen-macro-support wasm-bindgen-shared";

pub fn native(root: &Path, denied: &[&str], graph: &Graph) -> Result<()> {
    let selected = composition::Selection {
        root,
        graph,
        target: "all",
    };
    let present = |(n, _): &(&str, &str)| graph.contains_key(*n);
    let normal = [("pipit-save", "storage")]
        .into_iter()
        .filter(present)
        .collect::<Vec<_>>();
    let extra: Vec<_> = graph
        .keys()
        .map(String::as_str)
        .filter(|n| {
            candidate(n)
                && !headless::CASES
                    .iter()
                    .chain(standalone::CASES)
                    .any(|(k, _)| k == n)
        })
        .map(|n| (n, &["", "default", "all"][..]))
        .collect();
    engine::native_matrix(
        root,
        denied,
        standalone::CASES
            .iter()
            .chain(headless::CASES)
            .filter(|(n, _)| graph.contains_key(*n))
            .chain(&extra),
        &normal,
        &[],
        |name, flag, rows, dev| selected.validate(name, flag, rows, dev).map(drop),
    )
}
pub fn check(root: &Path, denied: &[&str], graph: &Graph) -> Result<()> {
    native(root, denied, graph)?;
    let cases: Vec<_> = matrix()
        .into_iter()
        .filter(|(n, _, _)| graph.contains_key(*n))
        .collect();
    parallel_each(&cases, |&(name, flags, target)| {
        case(root, name, flags, target, denied, graph)
    })
}
