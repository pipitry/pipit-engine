//! The umbrella may only compose public family roots and core packages.
use super::*;

const BASE: &str = "pipit-core pipit-headless pipit-sdl pipit-2d";
const CORE: &str = "flow ecs window playback pshd full";
const EXT: &str = "ui audio physics particles save addressables quickjs mod";
const BRIDGES: &str = "ui audio particles";

pub(super) fn edge(p: &Package, d: &Dep) -> bool {
    let Some(gate) = d.name.strip_prefix("pipit-") else {
        return false;
    };
    let base = listed(BASE, &d.name);
    if !(base || listed(CORE, gate) || listed(EXT, gate))
        || d.optional == base
        || d.kind.is_some()
        || d.target.is_some()
        || d.uses_default_features
        || !d.features.is_empty()
    {
        return false;
    }
    let alias = d.alias();
    let dep = format!("dep:{alias}");
    let bridge = format!("{gate}-sdl");
    if !base
        && !p
            .features
            .get(gate)
            .is_some_and(|v| v.as_slice() == std::slice::from_ref(&dep))
    {
        return false;
    }
    for (from, flags) in &p.features {
        for flag in flags {
            if flag == "native" || flag == alias || (flag == &dep && (base || from != gate)) {
                return false;
            }
            if flag == gate
                && !(from == "full-core" && listed(CORE, gate)
                    || from == "full-extensions" && listed(EXT, gate)
                    || from == &bridge && listed(BRIDGES, gate))
            {
                return false;
            }
            if let Some((name, feature)) = flag.split_once('/')
                && name.trim_end_matches('?') == alias
            {
                let native = match gate {
                    "sdl" => "full",
                    "2d" | "window" | "ui" | "audio" | "particles" => "sdl",
                    "full" => "native",
                    _ => return false,
                };
                if !(from == "native" && feature == native && name.ends_with('?') == d.optional
                    || from == &bridge
                        && listed(BRIDGES, gate)
                        && name == alias
                        && feature == "sdl")
                {
                    return false;
                }
            }
        }
    }
    true
}

pub(super) fn inventory(p: &Package) -> Result<()> {
    let mut expected = BTreeMap::from([
        ("default".to_owned(), vec![]),
        (
            "full-core".into(),
            CORE.split_whitespace().map(String::from).collect(),
        ),
        (
            "full-extensions".into(),
            EXT.split_whitespace().map(String::from).collect(),
        ),
        (
            "native".into(),
            vec![
                "pipit-sdl/full".into(),
                "pipit-2d/sdl".into(),
                "pipit-window?/sdl".into(),
                "pipit-full?/native".into(),
            ],
        ),
    ]);
    let mut deps: BTreeSet<_> = BASE.split_whitespace().map(String::from).collect();
    for gate in CORE.split_whitespace().chain(EXT.split_whitespace()) {
        deps.insert(format!("pipit-{gate}"));
        expected.insert(gate.into(), vec![format!("dep:pipit-{gate}")]);
    }
    for gate in BRIDGES.split_whitespace() {
        expected
            .get_mut("native")
            .context("native gate")?
            .push(format!("pipit-{gate}?/sdl"));
        expected.insert(
            format!("{gate}-sdl"),
            vec![gate.into(), format!("pipit-{gate}/sdl")],
        );
    }
    let mut actual = p.features.clone();
    for flags in expected.values_mut().chain(actual.values_mut()) {
        flags.sort();
    }
    ensure!(
        expected == actual
            && p.dependencies
                .iter()
                .all(|d| deps.remove(&d.name) && edge(p, d))
            && deps.is_empty(),
        "unexpected facade dependencies or feature composition"
    );
    Ok(())
}

#[test]
fn contract_is_transitive_not_a_facade_gate() {
    let p = &workspace_graph()["pipit-engine"];
    let d = Dep {
        name: "pipit-gpu".into(),
        ..Default::default()
    };
    assert!(!edge(p, &d));
    assert!(!p.features.contains_key("gpu"));
}

#[test]
fn no_hidden_or_mandatory_extensions() {
    let facade = &workspace_graph()["pipit-engine"];
    inventory(facade).unwrap();
    for gate in EXT.split_whitespace() {
        let mut p = facade.clone();
        let d = p
            .dependencies
            .iter_mut()
            .find(|d| d.name == format!("pipit-{gate}"))
            .unwrap();
        d.optional = false;
        assert!(inventory(&p).is_err());
        let mut p = facade.clone();
        p.features.insert("dormant".into(), vec![gate.into()]);
        assert!(inventory(&p).is_err());
    }
}
