//! Direct native edges have one owner. Restrict incoming feature edges too:
//! otherwise a dormant feature could alias a permitted gate without naming a crate.
use super::*;

pub(super) fn native_gates(owner: &str) -> Option<&'static str> {
    Some(match owner {
        "pipit-particles" => "sdl",
        "pipit-addressables" => "native-runtime build pack",
        "pipit-audio" => "vorbis sdl",
        _ => return None,
    })
}

fn gates(owner: &str) -> &'static str {
    match owner {
        "pipit-ui" => "ttf hot-reload",
        _ => native_gates(owner).unwrap_or_default(),
    }
}

fn device_backend(name: &str) -> bool {
    name.starts_with("wgpu")
        || listed(
            "naga raw-window-handle winit x11-dl wayland-client rodio cpal alsa",
            name,
        )
}

pub(super) fn valid(p: &Package, d: &Dep) -> bool {
    let (owner, name) = (p.name.as_str(), d.name.as_str());
    // Check the package identity before gate selection, including families
    // without legacy gates. An inactive target or rename still declares it.
    if name.ends_with("-sys")
            || name.ends_with("_sys")
            || name.starts_with("objc")
            || device_backend(name)
            || listed("ogg metal ash sdl3 coreaudio-rs find-msvc-tools shlex", name)
            // cc belongs to transitive build scripts, except UI's ttf bridge.
            || name == "cc" && owner != "pipit-ui"
            || name == "basis-universal" && owner != "pipit-addressables"
            || name == "image" && !listed("pipit-addressables pipit-particles", owner)
            || name == "lewton" && owner != "pipit-audio"
            || name.starts_with("quickjs-oxide") && owner != "pipit-quickjs"
            || name == "blake3" && !listed("pipit-addressables pipit-save pipit-quickjs", owner)
    {
        return false;
    }
    if banned(name)
        || p.features
            .keys()
            .any(|f| crate::retirement::obsolete(owner, f))
    {
        return false;
    }
    let protected = gates(owner);
    if protected.is_empty() {
        return true;
    }
    if p.features
        .values()
        .flatten()
        .any(|flag| listed(protected, flag))
    {
        return false;
    }
    match (owner, name) {
        ("pipit-audio", _) | ("pipit-particles", "pipit-sdl") => true,
        _ => d.forwarded(p).next().is_none(),
    }
}
pub fn required_forward(p: &Package, d: &Dep, gate: &str, feature: &str) -> bool {
    d.kind.is_none()
        && !d.optional
        && !d.uses_default_features
        && d.features.is_empty()
        && d.forwarded(p).eq([(gate, feature)])
        // forwarded() normalizes `?/`; require a strong edge and no aliases of its gate.
        && p.features[gate].contains(&format!("{}/{feature}", d.alias()))
        && !p.features.values().flatten().any(|flag| flag == gate)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_gates_deny_dormant_forwarding() {
        for (owner, gate, forbidden) in [
            ("pipit-addressables", "pack", "build"),
            ("pipit-addressables", "build", "pack"),
            ("pipit-audio", "vorbis", "sdl"),
            ("pipit-audio", "sdl", "vorbis"),
            ("pipit-particles", "dormant", "sdl"),
        ] {
            let mut p = Package {
                name: owner.into(),
                ..Default::default()
            };
            let dep = Dep::default();
            assert!(valid(&p, &dep));
            p.features.insert(gate.into(), vec![forbidden.into()]);
            assert!(!valid(&p, &dep), "{owner}/{gate} -> {forbidden}");
        }
    }
}
