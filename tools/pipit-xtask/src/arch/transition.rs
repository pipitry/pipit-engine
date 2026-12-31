//! Direct native edges have one owner. Restrict incoming feature edges too:
//! otherwise a dormant feature could alias a permitted gate without naming a crate.
use super::*;

fn parents(owner: &str, gate: &str) -> &'static str {
    match (owner, gate) {
        ("pipit-full", "sdl") => "native",
        _ => "",
    }
}

fn gates(owner: &str) -> &'static str {
    match owner {
        "pipit-2d" => "sdl",
        "pipit-full" => "sdl native",

        _ => "",
    }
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
    let native = match (owner, name) {
        ("pipit-full", "pipit-sdl") => ("sdl", "full"),
        ("pipit-full", _) => return d.forwarded(p).next().is_none(),
        _ => return !listed("raw-window-handle async-fs icu_provider", name) && !banned(name),
    };
    d.kind.is_none()
        && !d.optional
        && !d.uses_default_features
        && d.features.is_empty()
        && d.forwarded(p).eq([native])
        // forwarded() normalizes optional `?/` edges; native bridges are mandatory.
        && p.features[native.0].contains(&format!("{}/{}", d.alias(), native.1))
}
