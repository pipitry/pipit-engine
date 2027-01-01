//! Additional capability budgets for packages with a native or data ABI.
use super::*;

pub(super) fn check(p: &Package) -> Result<()> {
    let name = p.name.as_str();
    if let Some(gates) = transition::native_gates(name) {
        for feature in p.features.keys() {
            ensure!(
                feature == "default" || listed(gates, feature),
                "{name}: unexpected feature {feature}"
            );
        }
        for gate in gates.split_ascii_whitespace() {
            ensure!(
                p.features.contains_key(gate),
                "{name}: missing feature {gate}"
            );
        }
    }
    ensure!(
        p.features.get("default").is_some_and(Vec::is_empty),
        "{name} [default]: empty defaults required"
    );
    ensure!(
        name == "pipit-ui"
            || !p
                .targets
                .iter()
                .any(|t| t.kind.iter().any(|k| k == "custom-build")),
        "{name}: native build script"
    );
    ensure!(
        !host_token(&p.metadata.to_string())
            && !host_token(&serde_json::to_string(&p.features)?)
            && p.dependencies
                .iter()
                .all(|d| !host_token(d.alias()) && d.features.iter().all(|f| !banned(f))),
        "{name}: forbidden metadata or feature"
    );

    if name == "pipit-mod" {
        ensure!(
            p.features.len() == 1 && p.dependencies.iter().any(|d| d.name == "pipit-quickjs"),
            "pipit-mod requires the protocol-only scripting interface"
        );
    }
    if name == "pipit-quickjs" {
        for (gate, parent, count) in [
            ("checksum", "", 1),
            ("build", "checksum", 2),
            ("runtime", "checksum", 2),
            ("serde", "runtime", 3),
        ] {
            ensure!(
                p.features
                    .get(gate)
                    .is_some_and(|v| v.len() == count
                        && (parent.is_empty() || v.iter().any(|f| f == parent))),
                "{name}: invalid {gate} capability"
            );
        }
        ensure!(p.features.len() == 5, "{name}: unexpected feature");
    }
    if name == "pipit-ui" {
        ensure!(
            p.features
                .get("ttf")
                .is_some_and(|flags| flags == &["dep:cc"])
                && p.features
                    .get("sdl")
                    .is_some_and(|flags| flags == &["gpu", "dep:pipit-sdl"])
                && p.features.get("hot-reload").is_some_and(Vec::is_empty),
            "pipit-ui: ttf and sdl must be independent"
        );
    }

    Ok(())
}

fn known_profile(name: &str) -> bool {
    transition::native_gates(name).is_some()
        || listed(
            "pipit-physics pipit-save pipit-ui pipit-css pipit-ui-macros",
            name,
        )
}

fn lower(owner: &str) -> &'static str {
    match owner {
        "pipit-ui-macros" => "pipit-css",
        "pipit-ui" => "pipit-css pipit-ui-macros",
        "pipit-audio" => "pipit-sdl",
        "pipit-physics" => "pipit-core pipit-ecs",
        "pipit-particles" => "pipit-core",

        _ => "",
    }
}

fn quickjs_edge(p: &Package, d: &Dep) -> bool {
    let n = d.name.as_str();
    let gates = match n {
        "blake3" => "checksum",
        "quickjs-oxide" if !d.uses_default_features && d.features.is_empty() => "build runtime",
        "serde" | "serde_json" => "serde",
        _ => return false,
    };
    let dep = format!("dep:{}", d.alias());
    d.optional
        && d.kind.is_none()
        && d.target.is_none()
        && d.forwarded(p).next().is_none()
        && gates
            .split_whitespace()
            .all(|g| p.features.get(g).is_some_and(|v| v.contains(&dep)))
        && p.features
            .iter()
            .all(|(g, v)| !v.contains(&dep) || listed(gates, g))
}

pub fn edge(p: &Package, d: &Dep) -> bool {
    if !common_edge(p, d) || !transition::valid(p, d) {
        return false;
    }
    if p.name == "pipit-mod" {
        return d.kind.is_none()
            && d.target.is_none()
            && !d.optional
            && d.forwarded(p).next().is_none()
            && match d.name.as_str() {
                "pipit-quickjs" => {
                    d.path.is_some() && !d.uses_default_features && d.features.is_empty()
                }
                name => d.path.is_none() && listed("serde serde_json toml sha2 semver", name),
            };
    }
    if p.name == "pipit-quickjs" {
        return quickjs_edge(p, d);
    }
    drawing_or_data_edge(p, d)
}

fn drawing_or_data_edge(p: &Package, d: &Dep) -> bool {
    let (o, n) = (p.name.as_str(), d.name.as_str());
    if listed("pipit-ui pipit-particles", o) && n == "pipit-gpu" {
        return crate::arch::transition::optional_graphics(p, d, "gpu", "sdl");
    }
    if o == "pipit-particles" && n == "pipit-sdl" {
        return d.kind.is_none()
            && !d.uses_default_features
            && d.features.is_empty()
            && d.isolated(p, "sdl")
            && d.target.is_none()
            && p.features["sdl"].contains(&format!("{}/gpu", d.alias()))
            && p.features["sdl"].iter().any(|f| f == "gpu")
            && p.features["sdl"].len() == 3;
    }

    if o == "pipit-ui" && n == "pipit-sdl" {
        return d.kind.is_none()
            && d.target.is_none()
            && !d.uses_default_features
            && d.features == ["gpu"]
            && d.isolated(p, "sdl");
    }
    // The graph verifies declarations, exact paths and license boundaries.
    // A family declaration never authorizes native feature forwarding.
    if candidate(n) && !listed(lower(o), n) {
        return d
            .path
            .as_ref()
            .is_some_and(|dir| dir.ancestors().any(|a| a.ends_with("extensions")))
            && d.features.is_empty()
            && d.forwarded(p).next().is_none();
    }
    if candidate(o) && !known_profile(o) && pipit(n) {
        return !listed(
            "pipit-wgpu pipit-gpu pipit-pshd pipit-sdl pipit-full pipit-engine pipit-2d pipit-window",
            n,
        ) && d.features.is_empty()
            && d.forwarded(p).next().is_none();
    }
    if (d.path.is_some() || n.starts_with("pipit-") || n == "pipit") && !listed(lower(o), n) {
        return false;
    }
    match o {
        "pipit-ui" if n == "cc" => {
            d.kind.as_deref() == Some("build")
                && d.features.is_empty()
                && !d.uses_default_features
                && d.isolated(p, "ttf")
        }
        "pipit-ui" => {
            d.kind.is_none()
                && !d.optional
                && (listed("bytemuck serde serde_json slotmap smallvec taffy", n)
                    || listed(lower(o), n) && !d.uses_default_features && d.features.is_empty())
        }
        "pipit-css" | "pipit-ui-macros" => {
            !n.starts_with("bevy") && !listed("wgpu winit rodio rusqlite", n)
        }
        "pipit-physics" => {
            d.dev() && n == "serde_json"
                || d.kind.is_none() && listed("pipit-core pipit-ecs serde", n)
        }
        "pipit-save" => {
            d.dev() && n == "proptest"
                || d.kind.is_none()
                    && listed("serde serde_json blake3 rusqlite", n)
                    && d.isolated(p, "storage")
        }
        "pipit-audio" if n == "pipit-sdl" => {
            d.target.is_none()
                && transition::required_forward(p, d, "sdl", "audio")
                && !p
                    .features
                    .values()
                    .flatten()
                    .any(|f| f == d.alias() || f == &format!("dep:{}", d.alias()))
                && p.features["sdl"].len() == 1
        }
        "pipit-audio" if n == "lewton" => {
            d.kind.is_none()
                && d.target.is_none()
                && d.uses_default_features
                && d.features.is_empty()
                && d.isolated(p, "vorbis")
                && p.features["vorbis"].len() == 1
        }
        "pipit-particles" if n == "image" => {
            d.kind.is_none()
                && d.target.is_none()
                && !d.optional
                && !d.uses_default_features
                && d.features == ["png"]
                && d.forwarded(p).next().is_none()
        }
        "pipit-addressables" if listed("basis-universal image blake3", n) => {
            let other = match n {
                "basis-universal" => None,
                "image" => Some("native-runtime"),
                _ => None,
            };
            let dep = format!("dep:{}", d.alias());
            d.kind.is_none()
                && d.target.is_none()
                && d.optional
                && if n == "image" {
                    !d.uses_default_features
                        && (d.features == ["png", "jpeg"] || d.features == ["jpeg", "png"])
                } else {
                    d.uses_default_features && d.features.is_empty()
                }
                && d.forwarded(p).next().is_none()
                && p.features
                    .get("build")
                    .is_some_and(|f| f.len() == 3 && f.contains(&dep))
                && (n == "basis-universal"
                    || p.features
                        .get("pack")
                        .is_some_and(|f| f.len() == 2 && f.contains(&dep)))
                && other.is_none_or(|gate| {
                    p.features
                        .get(gate)
                        .is_some_and(|f| f.len() == 1 && f.contains(&dep))
                })
                && p.features.iter().all(|(from, flags)| {
                    flags.iter().all(|f| {
                        f != d.alias()
                            && (f != &dep
                                || from == "build"
                                || (from == "pack" && n != "basis-universal")
                                || Some(from.as_str()) == other)
                    })
                })
        }
        "pipit-audio" => false,
        _ => !banned(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_drawing_only_accepts_the_isolated_gpu_edge() {
        {
            let owner = "pipit-particles";
            let mut package = Package {
                name: owner.into(),
                ..Default::default()
            };
            let mut dep = Dep {
                name: "pipit-sdl".into(),
                optional: true,
                ..Default::default()
            };
            let features = vec!["dep:pipit-sdl".into(), "pipit-sdl/gpu".into(), "gpu".into()];
            package.features.insert("sdl".into(), features);
            assert!(edge(&package, &dep));
            dep.optional = false;
            assert!(!edge(&package, &dep));
            dep.optional = true;
            for flag in ["sdl", "dep:pipit-sdl", "pipit-sdl?/gpu"] {
                package.features.insert("other".into(), vec![flag.into()]);
                assert!(!edge(&package, &dep));
            }
            package.features.remove("other");
            dep.rename = Some("bridge".into());
            package.features.insert(
                "sdl".into(),
                vec!["dep:bridge".into(), "bridge/gpu".into(), "gpu".into()],
            );
            assert!(edge(&package, &dep));
            package.features.get_mut("sdl").unwrap()[1] = "bridge?/gpu".into();
            assert!(!edge(&package, &dep));
            package.features.get_mut("sdl").unwrap()[1] = "bridge/full".into();
            assert!(!edge(&package, &dep));
        }
    }

    #[test]
    fn only_vorbis_can_enable_lewton() {
        let mut audio = Package {
            name: "pipit-audio".into(),
            ..Default::default()
        };
        audio
            .features
            .insert("vorbis".into(), vec!["dep:lewton".into()]);
        let mut decoder = Dep {
            name: "lewton".into(),
            optional: true,
            uses_default_features: true,
            ..Default::default()
        };
        assert!(edge(&audio, &decoder));
        for flag in ["vorbis", "dep:lewton", "lewton?/ogg"] {
            audio.features.insert("default".into(), vec![flag.into()]);
            assert!(!edge(&audio, &decoder));
        }
        audio.features.remove("default");
        for kind in ["build", "dev"] {
            decoder.kind = Some(kind.into());
            assert!(!edge(&audio, &decoder));
        }
        decoder.kind = None;
        decoder.optional = false;
        assert!(!edge(&audio, &decoder));
    }

    #[test]
    fn aliases_do_not_hide_weak_or_unowned_codec_and_audio_edges() {
        for (owner, name, gate, value) in [
            (
                "pipit-addressables",
                "basis-universal",
                "build",
                "dep:decoder",
            ),
            ("pipit-audio", "lewton", "vorbis", "dep:decoder"),
            ("pipit-audio", "pipit-sdl", "sdl", "decoder/audio"),
        ] {
            let mut p = Package {
                name: owner.into(),
                ..Default::default()
            };
            let d = Dep {
                name: name.into(),
                rename: Some("decoder".into()),
                optional: name != "pipit-sdl",
                uses_default_features: name != "pipit-sdl",
                ..Default::default()
            };
            p.features.insert(gate.into(), vec![value.into()]);
            if owner == "pipit-addressables" {
                p.features.insert(
                    "build".into(),
                    vec![value.into(), "dep:image".into(), "dep:blake3".into()],
                );
            }
            assert!(edge(&p, &d));
            for flag in [gate, "decoder?/audio", "decoder/other", "dep:decoder"] {
                p.features.insert("hidden".into(), vec![flag.into()]);
                assert!(!edge(&p, &d), "{owner} {flag}");
            }
            p.features.remove("hidden");
            p.features.get_mut(gate).unwrap()[0] = "decoder?/audio".into();
            assert!(!edge(&p, &d));
        }
    }
}
