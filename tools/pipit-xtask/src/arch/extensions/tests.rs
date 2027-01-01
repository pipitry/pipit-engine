use super::*;
use serde_json::json;

fn fixture() -> (Graph, Files) {
    let root = Path::new("../..").canonicalize().unwrap();
    let mut graph = Graph::new();
    let mut files = Files::new();
    for name in [
        "pipit-alpha",
        "pipit-beta",
        "pipit-helper",
        "pipit-blocked",
        "pipit-core",
        "host",
    ] {
        let mut p = workspace_graph()["pipit-core"].clone();
        p.name = name.into();
        p.dependencies.clear();
        let mut dir = format!("crates/{name}");
        if candidate(name) {
            dir = format!("extensions/{name}");
            p.metadata =
                json!({"pipit":{"kind":"extension", "release":"ready", "requires_extensions":[]}});
            if name == "pipit-helper" {
                dir = "extensions/pipit-alpha/crates/helper".into();
                p.metadata["pipit"]["kind"] = json!("extension-helper");
                p.metadata["pipit"]["family"] = json!("pipit-alpha");
            }
            if name == "pipit-blocked" {
                p.publish = Some(vec![]);
                p.metadata["pipit"]["release"] = json!(PENDING);
            }
            let manifest = fs::read_to_string(&p.manifest_path)
                .unwrap()
                .replace("pipit-core", name)
                .replace(
                    "publish = true",
                    if name == "pipit-blocked" {
                        "publish = false"
                    } else {
                        "publish = true"
                    },
                );
            files.insert(format!("{dir}/Cargo.toml"), manifest);
            files.insert(format!("{dir}/README.md"), "notice".into());
            files.insert(format!("{dir}/LICENSE"), publish::LICENSE.into());
        }
        p.manifest_path = root.join(dir).join("Cargo.toml");
        graph.insert(name.into(), p);
    }
    (graph, files)
}

fn link(g: &mut Graph, from: &str, to: &str, kind: Option<&str>, declare: Option<&str>) {
    let d = Dep {
        name: to.into(),
        rename: Some("innocent".into()),
        kind: kind.map(str::to_owned),
        target: Some("cfg(windows)".into()),
        path: g[to].manifest_path.parent().map(Path::to_owned),
        optional: kind != Some("dev"),
        req: format!("^{}", g[to].version),
        ..Default::default()
    };
    let p = g.get_mut(from).unwrap();
    p.dependencies.push(d);
    if let Some(family) = declare {
        p.metadata["pipit"]["requires_extensions"] = json!([family]);
    }
}

fn check(g: &Graph, files: &Files) -> Result<()> {
    inventory(Path::new("../.."), g, files)
}

#[test]
fn projection_rejects_dormant_capabilities_and_incoming_compiler_edges() {
    let (mut g, _) = fixture();
    let compiler = shader::COMPILER;
    g.insert(compiler.into(), workspace_graph()[compiler].clone());
    order(&g, &Members::new()).unwrap();
    for name in ["naga", "pipit-pshd"] {
        let mut bad = g.clone();
        let mut dep = g[compiler]
            .dependencies
            .iter()
            .find(|d| d.name == name)
            .unwrap()
            .clone();
        dep.target = Some("cfg(any())".into());
        bad.get_mut("pipit-core").unwrap().dependencies.push(dep);
        assert!(order(&bad, &Members::new()).is_err());
    }
    link(&mut g, "pipit-core", compiler, None, None);
    assert!(order(&g, &Members::new()).is_err());
}

#[test]
fn link_tracks_the_target_package_version() {
    for version in ["0.1.0", "0.2.0", "0.2.1", "1.0.0"] {
        let (mut g, files) = fixture();
        g.get_mut("pipit-helper").unwrap().version = version.into();
        link(&mut g, "pipit-alpha", "pipit-helper", None, None);
        check(&g, &files).unwrap();
        assert_eq!(g["pipit-alpha"].dependencies[0].req, format!("^{version}"));
    }
}

#[test]
fn exact_declarations_across_all_tables_and_aliases() {
    for kind in [None, Some("build"), Some("dev")] {
        let (mut graph, files) = fixture();
        check(&graph, &files).unwrap();
        link(&mut graph, "pipit-alpha", "pipit-helper", kind, None);
        link(
            &mut graph,
            "pipit-helper",
            "pipit-beta",
            kind,
            Some("pipit-beta"),
        );
        check(&graph, &files).unwrap();
        let members = discover(Path::new("../.."), &graph, &files).unwrap();
        let sorted = order(&graph, &members).unwrap();
        assert_eq!(sorted, order(&graph, &members).unwrap());
        let pos = |name| sorted.iter().position(|&s| s == name).unwrap();
        assert!(
            pos("pipit-beta") < pos("pipit-helper") && pos("pipit-helper") < pos("pipit-alpha")
        );
        for bad in [
            json!([]),
            json!(["innocent"]),
            json!(["pipit-alpha"]),
            json!(["pipit-beta", "pipit-beta"]),
            json!(["pipit-helper"]),
        ] {
            graph.get_mut("pipit-helper").unwrap().metadata["pipit"]["requires_extensions"] = bad;
            assert!(
                check(&graph, &files)
                    .unwrap_err()
                    .to_string()
                    .contains("requires_extensions")
            );
        }
    }
}

#[test]
fn rejects_ghosts_hidden_manifests_wrong_family_and_release_drift() {
    let (g, mut files) = fixture();
    check(&g, &files).unwrap();
    for (key, value) in [
        ("family", json!("pipit-beta")),
        ("kind", json!("extension")),
        ("requires_extensions", json!(null)),
        ("release", json!(PENDING)),
        ("unknown", json!([])),
    ] {
        let mut graph = g.clone();
        graph.get_mut("pipit-helper").unwrap().metadata["pipit"][key] = value;
        assert!(check(&graph, &files).is_err(), "{key}");
    }
    let mut graph = g.clone();
    graph.get_mut("pipit-beta").unwrap().metadata["pipit"]["requires_extensions"] =
        json!(["pipit-alpha"]);
    assert!(
        check(&graph, &files)
            .unwrap_err()
            .to_string()
            .contains("unused requires_extensions")
    );
    let mut graph = g.clone();
    graph
        .get_mut("pipit-alpha")
        .unwrap()
        .features
        .insert("default".into(), vec!["native".into()]);
    assert!(check(&graph, &files).is_err());
    let mut graph = g.clone();
    graph.get_mut("pipit-alpha").unwrap().manifest_path = g["host"].manifest_path.clone();
    assert!(check(&graph, &files).is_err());
    files.insert(
        "extensions/pipit-alpha/.hidden/Cargo.toml".into(),
        String::new(),
    );
    assert!(check(&g, &files).is_err());
}

#[test]
fn rejects_cycles_on_packages_and_on_the_family_quotient() {
    for target in ["pipit-helper", "pipit-alpha"] {
        let (mut g, files) = fixture();
        link(
            &mut g,
            "pipit-beta",
            target,
            Some("dev"),
            Some("pipit-alpha"),
        );
        check(&g, &files).unwrap();
        link(
            &mut g,
            "pipit-helper",
            "pipit-beta",
            None,
            Some("pipit-beta"),
        );
        assert!(format!("{:#}", check(&g, &files).unwrap_err()).contains("cycle"));
    }
    let (mut g, files) = fixture();
    link(&mut g, "pipit-alpha", "pipit-helper", None, None);
    link(&mut g, "pipit-helper", "pipit-alpha", Some("dev"), None);
    assert!(check(&g, &files).unwrap_err().to_string().contains("cycle"));
}

#[test]
fn boundaries_are_not_bypassed_by_renames_or_dormant_targets() {
    for (from, to, expected) in [
        ("pipit-core", "pipit-beta", "core boundary"),
        ("pipit-core", "host", "core boundary"),
        ("pipit-alpha", "host", "host dependency"),
        ("pipit-alpha", "pipit-blocked", "blocked package"),
    ] {
        let (mut g, files) = fixture();
        let declaration = (candidate(from) && candidate(to)).then_some(to);
        link(&mut g, from, to, Some("dev"), declaration);
        let err = check(&g, &files).unwrap_err();
        assert!(
            err.to_string().contains(expected),
            "{from} -> {to}: {err:#}"
        );
        let path = g["host"].manifest_path.parent().unwrap().to_owned();
        let d = &mut g.get_mut(from).unwrap().dependencies[0];
        d.name = "pipit-beta".into();
        d.path = Some(path);
        assert!(
            check(&g, &files)
                .unwrap_err()
                .to_string()
                .contains("unregistered")
        );
        g.get_mut(from).unwrap().dependencies[0].path = None;
        assert!(
            check(&g, &files)
                .unwrap_err()
                .to_string()
                .contains("shadow")
        );
    }
}

#[test]
fn source_guard_includes_docs_tests_tools_and_aliases() {
    for path in [
        "crates/pipit-engine/README.md",
        "extensions/pipit-alpha/tests/a.rs",
        "tools/pipit-shaderc/x",
        "tools/pipit-xtask/test.py",
    ] {
        for text in [
            concat!("// P", "vZ"),
            concat!("向", "日葵"),
            concat!("..\\", "assets\\thing"),
            concat!("use p", "vz_host as h;"),
        ] {
            assert!(sources(&Files::from([(path.into(), text.into())]), &[]).is_err());
        }
    }
    let d = Dep {
        name: concat!("p", "vz-host").into(),
        rename: Some("backend".into()),
        ..Default::default()
    };
    assert!(!edge(&fixture().0["pipit-beta"], &d));
}

#[test]
fn bitset_boundaries_and_all_four_node_topologies() {
    let unit = Node {
        kind: Kind::Extension,
        release: Release::Ready,
        family: 0,
        dependencies: 0,
        declared: 0,
    };
    assert!(validate::<64>(&[unit; 65]).is_err());
    let mut full = [unit; 64];
    full[0].dependencies = 1 << 63;
    assert_eq!(validate::<64>(&full).unwrap()[63], 0);
    assert!(validate::<64>(&full[..63]).is_err());
    // Independent transitive-closure oracle for every adjacency matrix.
    for mask in 0..=u16::MAX {
        let nodes = std::array::from_fn::<_, 4, _>(|i| Node {
            dependencies: u64::from((mask >> (4 * i)) & 15),
            ..unit
        });
        let mut reach = nodes.map(|n| n.dependencies);
        for via in 0..4 {
            for i in 0..4 {
                if reach[i] & (1 << via) != 0 {
                    reach[i] |= reach[via];
                }
            }
        }
        let result = validate::<4>(&nodes);
        assert_eq!(result.is_ok(), (0..4).all(|i| reach[i] & (1 << i) == 0));
        if let Ok(order) = result {
            let mut done = 0;
            for i in order {
                assert_eq!(nodes[i].dependencies & !done, 0);
                done |= 1 << i;
            }
            assert_eq!(done, 15);
        }
    }
}

#[test]
fn facade_can_compose_but_never_be_a_lower_layer_dependency() {
    for (from, to) in [
        ("pipit-core", "pipit-engine"),
        ("pipit-alpha", "pipit-engine"),
        ("pipit-engine", "host"),
    ] {
        let (mut g, files) = fixture();
        let mut facade = workspace_graph()["pipit-engine"].clone();
        facade.dependencies.clear();
        g.insert(facade.name.clone(), facade);
        link(&mut g, "pipit-engine", "pipit-beta", None, None);
        check(&g, &files).unwrap();
        link(&mut g, from, to, Some("dev"), None);
        assert!(check(&g, &files).is_err());
    }
}
