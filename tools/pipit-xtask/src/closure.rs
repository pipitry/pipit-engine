use crate::{
    arch::{banned, listed},
    *,
};
pub mod extensions;
mod facade;
pub mod platform;
pub mod standalone;
pub const IOS: &str = "aarch64-apple-ios";
pub const ANDROID: &str = "aarch64-linux-android";

// `default,...` means Cargo defaults PLUS explicit features; `all` is
// deliberately resolved by Cargo, never approximated by enumerating features.
fn selection(cmd: &mut Command, features: &str) {
    let flags = match features {
        "all" => {
            cmd.arg("--all-features");
            return;
        }
        "default" => return,
        f if f.starts_with("default,") => &f[8..],
        f => {
            cmd.arg("--no-default-features");
            f
        }
    };
    if !flags.is_empty() {
        cmd.args(["--features", flags]);
    }
}
pub fn wants(flags: &str, feature: &str) -> bool {
    flags == "all" || flags.split(',').any(|f| f == feature)
}
pub fn tree(root: &Path, name: &str, features: &str, target: &str) -> Result<String> {
    resolved(root, name, features, target, name.is_empty())
}
pub fn resolved(
    root: &Path,
    name: &str,
    features: &str,
    target: &str,
    dev: bool,
) -> Result<String> {
    selected_tree(root, name, features, target, dev, &[])
}

pub fn selected_tree(
    root: &Path,
    name: &str,
    features: &str,
    target: &str,
    dev: bool,
    prune: &[&str],
) -> Result<String> {
    let mut cmd = driver();
    cmd.current_dir(root).args([
        "tree",
        "--locked",
        "--edges",
        if dev {
            "normal,build,dev"
        } else {
            "normal,build"
        },
        "--prefix",
        "none",
        "--format",
        "{p}|{f}",
    ]);
    if name.is_empty() {
        cmd.arg("--workspace");
    } else {
        cmd.args(["-p", name]);
    }
    for package in prune {
        cmd.args(["--prune", package]);
    }
    selection(&mut cmd, features);
    if !target.is_empty() {
        cmd.args(["--target", target]);
    }
    output(&mut cmd)
}
fn forbidden(name: &str, flags: &str, dep: &str, enabled: &str) -> bool {
    if dep.starts_with("pipit-") && !arch::pipit(dep) && !arch::tool(dep) {
        return true;
    }
    if name == "pipit-wgpu" {
        return false;
    }
    if let Some(bad) = platform::forbidden(name, flags, dep, enabled)
        .or_else(|| standalone::forbidden(name, flags, dep, enabled))
    {
        return bad;
    }
    let has = |flag: &str| enabled.split([',', ' ']).any(|x| x == flag);
    if dep == "pipit-shaderc"
        || dep == "pipit-pshd" && (has("encode") || has("portable"))
        || dep == "pipit-sdl" && ["audio", "window", "gpu"].into_iter().any(has)
    {
        return true;
    }
    match name {
        "pipit-core" | "pipit-ecs" => dep != name,
        "pipit-headless" => !listed("pipit-headless pipit-core pipit-ecs", dep),
        "pipit-playback" | "pipit-flow" => {
            dep != name
                && (dep.starts_with("pipit")
                    || dep.starts_with("bevy")
                    || dep.starts_with("wgpu")
                    || listed("winit rodio rusqlite ron", dep))
        }
        _ => true,
    }
}
pub fn reject_tokens(tree: &str, denied: &[&str]) -> Result<()> {
    for row in tree.lines() {
        if let Some(dep) = row.split_whitespace().next() {
            ensure!(
                !denied
                    .iter()
                    .any(|s| dep.to_ascii_lowercase().contains(&s.to_ascii_lowercase())),
                "forbidden package {dep}"
            );
        }
    }
    Ok(())
}
pub fn audit<'a>(
    name: &str,
    target: &str,
    tree: &'a str,
    forbidden: impl Fn(&str, &str) -> bool,
) -> Result<BTreeSet<&'a str>> {
    audit_selection(name, target, tree, false, forbidden)
}
fn audit_selection<'a>(
    name: &str,
    target: &str,
    tree: &'a str,
    alternate: bool,
    forbidden: impl Fn(&str, &str) -> bool,
) -> Result<BTreeSet<&'a str>> {
    let mut packages = BTreeSet::new();
    for row in tree.lines().filter(|r| !r.trim().is_empty()) {
        let (pkg, enabled) = row.split_once('|').context("malformed tree row")?;
        let dep = pkg
            .split_whitespace()
            .next()
            .context("missing dependency")?;
        let has = |flag: &str| enabled.split([',', ' ']).any(|s| s == flag);
        let version = pkg
            .split_whitespace()
            .nth(1)
            .and_then(|v| v.strip_prefix('v'));
        let authorized = if alternate
            && (graphics::restricted(dep)
                || shader::restricted(dep)
                || matches!(dep, "pipit-wgpu" | "hashbrown" | "foldhash"))
        {
            graphics::row("pipit-wgpu", dep, version, enabled) == Some(true)
        } else {
            graphics::row(name, dep, version, enabled)
                .or_else(|| shader::row(name, dep, version, enabled))
                .unwrap_or_else(|| !banned(dep))
        };
        packages.insert(dep);
        let mobile = matches!(target, ANDROID | IOS);
        ensure!(
            !enabled
                .split([',', ' '])
                .any(|f| crate::retirement::obsolete(dep, f) && dep.starts_with("pipit"))
                && !forbidden(dep, enabled)
                && authorized
                && (name == shader::COMPILER || dep != shader::COMPILER)
                && (dep != "pipit-pshd"
                    || matches!(name, "pipit-pshd" | "pipit-wgpu" | shader::COMPILER)
                    || alternate && standalone::exact(enabled, "portable")
                    || !(has("encode") || has("portable")))
                && !(mobile && listed("x11-dl wayland-client", dep)),
            "unexpected {row}"
        );
        if target == IOS && matches!(dep, "rusqlite" | "libsqlite3-sys") {
            ensure!(!has("bundled"), "iOS requires system SQLite");
        }
    }
    ensure!(packages.contains(name), "missing tree root {name}");
    Ok(packages)
}

pub fn validate(name: &str, flags: &str, target: &str, tree: &str) -> Result<()> {
    let alternate = name == "pipit-full" && (wants(flags, "wgpu") || wants(flags, "wgpu-native"));
    let packages = audit_selection(name, target, tree, alternate, |dep, enabled| {
        forbidden(name, flags, dep, enabled) || listed("cpal alsa alsa-sys", dep)
    })?;
    platform::required(name, flags, &packages)?;
    standalone::required(name, flags, &packages)?;
    ensure!(
        packages.contains("pipit-flow")
            == (name == "pipit-flow" || name == "pipit-engine" && wants(flags, "flow")),
        "incorrect flow closure"
    );
    if name == "pipit-headless" {
        ensure!(
            packages.contains("pipit-core") && packages.contains("pipit-ecs"),
            "{name}: missing native dependencies"
        );
    }
    Ok(())
}
fn case(root: &Path, name: &str, features: &str, target: &str, denied: &[&str]) -> Result<()> {
    let resolved = tree(root, name, features, target)?;
    reject_tokens(&resolved, denied)?;
    validate(name, features, target, &resolved)
        .with_context(|| format!("{name} [{features}] {target}"))
}
pub fn matrix() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut cases = vec![];
    for (name, flags) in [
        ("pipit-core", ""),
        ("pipit-ecs", ""),
        ("pipit-headless", ""),
        ("pipit-flow", ""),
        ("pipit-playback", ""),
        ("pipit-engine", "flow default,flow"),
    ] {
        for flag in std::iter::once("").chain(flags.split_whitespace()) {
            cases.push((name, flag, ""));
        }
    }
    cases
}
const SERDE: &str = "serde serde_core serde_derive proc-macro2 quote syn unicode-ident";

/// Keep normal, dev and headless-test edges as distinct Cargo invocations.
/// Each consumer supplies its own feature and package policy.
pub fn native_matrix<'a>(
    root: &Path,
    denied: &[&str],
    paired: impl IntoIterator<Item = &'a (&'a str, &'a [&'a str])>,
    normal: &[(&str, &str)],
    headless: &[(&str, &str)],
    validate: impl Fn(&str, &str, &str, bool) -> Result<()> + Sync,
) -> Result<()> {
    #[derive(Clone, Copy)]
    enum Edges {
        Normal,
        Dev,
        HeadlessTests,
    }
    let mut cases = Vec::new();
    for &(name, flags) in paired {
        for &flag in flags {
            cases.push((name, flag, Edges::Normal));
            cases.push((name, flag, Edges::Dev));
        }
    }
    cases.extend(normal.iter().map(|&(n, f)| (n, f, Edges::Normal)));
    for &(name, selection) in headless {
        cases.push((name, "", Edges::Normal));
        cases.push((name, "default", Edges::Normal));
        cases.push((name, selection, Edges::HeadlessTests));
    }
    parallel_each(&cases, |&(name, flag, edges)| {
        let dev = match edges {
            Edges::HeadlessTests => return check_headless_tests(root, name, flag, denied),
            Edges::Normal => false,
            Edges::Dev => true,
        };
        let rows = resolved(root, name, flag, "all", dev)?;
        reject_tokens(&rows, denied)?;
        let label = if dev { "including dev" } else { "all" };
        validate(name, flag, &rows, dev).with_context(|| format!("{name} [{flag}] {label}"))
    })
}

/// Also run this subset for publish-check. `all` is resolved independently per root:
/// workspace-wide feature unification would enable legacy host features.
pub(crate) fn native(root: &Path, denied: &[&str]) -> Result<()> {
    facade::check(root, denied)?;
    platform::check(
        root,
        denied,
        &[
            ("pipit-core", "all"),
            ("pipit-ecs", "all"),
            ("pipit-headless", "all"),
            ("pipit-flow", "all"),
            ("pipit-playback", "all"),
        ],
        &[("pipit-ecs", "all"), ("pipit-headless", "all")],
    )
}
pub fn check_headless_tests(root: &Path, name: &str, flags: &str, denied: &[&str]) -> Result<()> {
    let tests = resolved(root, name, flags, "all", true)?;
    reject_tokens(&tests, denied)?;
    audit(name, "all", &tests, |dep, flags| {
        dep == "pipit-pshd" && !standalone::exact(flags, "")
    })?;
    headless_budget(&tests)
}
fn headless_budget(tests: &str) -> Result<()> {
    reject_tokens(
        tests,
        &[
            "bevy",
            "wgpu",
            "winit",
            "rodio",
            "sdl",
            "metal",
            "appkit",
            "audio",
            "cpal",
            "wayland",
            "x11-",
            "raw-window-handle",
        ],
    )
}
pub fn check(root: &Path, denied: &[&str]) -> Result<()> {
    native(root, denied)?;
    parallel_each(&matrix(), |&(name, flags, target)| {
        case(root, name, flags, target, denied)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closure_rejects_feature_unification() {
        let headless = "pipit-engine v0|default\npipit-2d v0|\npipit-core v0|\npipit-headless v0|\npipit-ecs v0|\npipit-pshd v0|\npipit-gpu v0|\npipit-sdl v0|";
        validate("pipit-engine", "default", "", headless).unwrap();
        for dep in [
            "wgpu",
            "winit",
            "rodio",
            "pipit-external",
            "basis-universal",
        ] {
            assert!(
                validate(
                    "pipit-engine",
                    "default",
                    "",
                    &format!("{headless}\n{dep} v0|")
                )
                .is_err()
            );
        }
    }
}

#[cfg(test)]
mod matrix_tests;
