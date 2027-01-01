//! Direct native edges have one owner. Restrict incoming feature edges too:
//! otherwise a dormant feature could alias a permitted gate without naming a crate.
use super::*;

fn parents(owner: &str, gate: &str) -> &'static str {
    match (owner, gate) {
        ("pipit-full", "gpu") => "wgpu",
        ("pipit-full", "wgpu") => "wgpu-native",
        ("pipit-2d", "gpu") => "sdl",
        ("pipit-full", "sdl") => "native",
        _ => "",
    }
}

fn gates(owner: &str) -> &'static str {
    match owner {
        "pipit-2d" => "gpu sdl",
        "pipit-full" => "gpu wgpu wgpu-native sdl native",

        _ => "",
    }
}

pub(super) fn optional_graphics(p: &Package, d: &Dep, gate: &str, parent: &str) -> bool {
    d.isolated_under(p, gate, Some(parent))
        && d.rename.is_none()
        && d.path.is_some()
        && d.kind.is_none()
        && d.target.is_none()
        && !d.uses_default_features
        && d.features.is_empty()
        && d.forwarded(p).next().is_none()
        && (gate != "gpu" || p.features[gate] == ["dep:pipit-gpu"])
}

pub(super) fn full_inventory(p: &Package) -> Result<()> {
    let gates = [
        ("default", ""),
        ("gpu", "dep:pipit-gpu"),
        ("wgpu", "gpu dep:pipit-wgpu"),
        ("wgpu-native", "wgpu pipit-sdl/window pipit-sdl/audio"),
        ("native", "sdl"),
        ("sdl", "pipit-sdl/full"),
    ];
    ensure!(
        p.features.len() == gates.len()
            && gates.iter().all(|(gate, expected)| p
                .features
                .get(*gate)
                .is_some_and(|v| v.iter().map(String::as_str).eq(expected.split_whitespace()))),
        "invalid pipit-full gates"
    );
    Ok(())
}

/// Mandatory, local, feature-free model edges cannot hide target-specific code.
pub(super) fn contract_edge(p: &Package, d: &Dep) -> bool {
    d.kind.is_none()
        && d.target.is_none()
        && d.path.is_some()
        && d.rename.is_none()
        && !d.optional
        && !d.uses_default_features
        && d.features.is_empty()
        && d.forwarded(p).next().is_none()
}

pub(super) fn valid(p: &Package, d: &Dep) -> bool {
    let (owner, name) = (p.name.as_str(), d.name.as_str());
    if p.features
        .keys()
        .any(|f| crate::retirement::obsolete(owner, f))
    {
        return false;
    }
    let protected = gates(owner);
    if protected.is_empty() {
        return true;
    }
    if p.features.iter().any(|(from, flags)| {
        flags
            .iter()
            .any(|flag| listed(protected, flag) && !listed(parents(owner, flag), from))
    }) {
        return false;
    }
    match (owner, name) {
        ("pipit-full", "pipit-sdl") => (),
        ("pipit-full", _) => return d.forwarded(p).next().is_none(),
        _ => return !listed("raw-window-handle async-fs icu_provider", name) && !banned(name),
    };
    d.kind.is_none()
        && !d.optional
        && !d.uses_default_features
        && d.features.is_empty()
        && d.forwarded(p).all(|(gate, flag)| {
            (gate == "sdl" && flag == "full"
                || gate == "wgpu-native" && matches!(flag, "window" | "audio"))
                && p.features[gate].contains(&format!("{}/{flag}", d.alias()))
        })
        && p.features
            .get("sdl")
            .is_some_and(|v| v == &[format!("{}/full", d.alias())])
}
