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
    (base || listed(CORE, gate) || listed(EXT, gate) || listed("gpu wgpu", gate))
        && d.optional != base
        && d.rename.is_none()
        && d.path.is_some()
        && d.kind.is_none()
        && d.target.is_none()
        && !d.uses_default_features
        && d.features.is_empty()
        && composition(p).is_ok()
}

fn composition(p: &Package) -> Result<()> {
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
                "gpu".into(),
                "pipit-sdl/full".into(),
                "pipit-2d/sdl".into(),
                "pipit-window?/sdl".into(),
                "pipit-full?/native".into(),
            ],
        ),
    ]);
    for (gate, flags) in [
        (
            "gpu",
            "dep:pipit-gpu pipit-2d/gpu pipit-ui?/gpu pipit-particles?/gpu pipit-full?/gpu",
        ),
        ("wgpu", "gpu dep:pipit-wgpu pipit-full?/wgpu"),
        (
            "wgpu-native",
            "wgpu pipit-sdl/window pipit-sdl/audio pipit-window?/sdl pipit-audio?/sdl pipit-full?/wgpu-native",
        ),
    ] {
        expected.insert(
            gate.into(),
            flags.split_whitespace().map(String::from).collect(),
        );
    }
    for gate in CORE.split_whitespace().chain(EXT.split_whitespace()) {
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
    ensure!(expected == actual, "unexpected facade feature composition");
    Ok(())
}
pub(super) fn inventory(p: &Package) -> Result<()> {
    composition(p)?;
    let mut deps: BTreeSet<_> = BASE
        .split_whitespace()
        .map(String::from)
        .chain(
            [CORE, EXT, "gpu wgpu"]
                .into_iter()
                .flat_map(str::split_whitespace)
                .map(|g| format!("pipit-{g}")),
        )
        .collect();
    ensure!(
        p.dependencies
            .iter()
            .all(|d| deps.remove(&d.name) && edge(p, d))
            && deps.is_empty(),
        "unexpected facade dependencies or feature composition"
    );
    Ok(())
}

#[test]
fn contract_is_an_optional_facade_gate() {
    let p = &workspace_graph()["pipit-engine"];
    let d = Dep {
        name: "pipit-gpu".into(),
        ..Default::default()
    };
    assert!(!edge(p, &d));
    assert!(p.features.contains_key("gpu"));
}

#[test]
fn reject_unowned_graphics_composition() {
    let graph = workspace_graph();
    let base = &graph["pipit-engine"];
    for (gate, leak) in [
        ("default", "gpu"),
        ("default", "wgpu"),
        ("full-core", "wgpu-native"),
        ("gpu", "pipit-sdl/gpu"),
        ("gpu", "pipit-ui/gpu"),
        ("gpu", "pipit-particles/gpu"),
        ("wgpu", "native"),
        ("wgpu", "pipit-full/wgpu"),
        ("wgpu", "pipit-sdl/window"),
        ("wgpu-native", "pipit-sdl/gpu"),
        ("wgpu-native", "pipit-sdl/full"),
        ("wgpu-native", "pipit-full?/native"),
        ("wgpu-native", "pipit-ui?/sdl"),
        ("wgpu-native", "pipit-particles?/sdl"),
        ("native", "wgpu"),
        ("audio-sdl", "wgpu"),
        ("ui-sdl", "wgpu"),
        ("particles-sdl", "wgpu"),
        ("dormant", "dep:pipit-gpu"),
        ("dormant", "dep:pipit-wgpu"),
        ("dormant", "pipit-full?/wgpu"),
        ("dormant", "pipit-2d/gpu"),
    ] {
        let mut p = base.clone();
        p.features.entry(gate.into()).or_default().push(leak.into());
        assert!(inventory(&p).is_err(), "{gate} -> {leak}");
    }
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
