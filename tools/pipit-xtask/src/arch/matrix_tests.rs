use super::*;

#[test]
fn contract_accepts_only_the_local_feature_free_reader() {
    let g = workspace_graph();
    let p = &g["pipit-gpu"];
    let reader = &p.dependencies[0];
    assert!(edge(p, reader));
    let path = "crates/pipit-gpu/Cargo.toml";
    let base = "[dependencies]\npipit-pshd = { workspace = true }\n";
    check_tables(path, &toml::from_str(base).unwrap()).unwrap();
    for kind in [None, Some("dev"), Some("build")] {
        for target in [None, Some("cfg(windows)")] {
            for name in [
                "pipit-sdl",
                "pipit-window",
                "cc",
                "driver",
                "sdl3-sys",
                "wgpu",
            ] {
                let dep = Dep {
                    name: name.into(),
                    kind: kind.map(String::from),
                    target: target.map(String::from),
                    ..reader.clone()
                };
                assert!(!edge(p, &dep));
                let scope = target.map(|t| format!("target.'{t}'.")).unwrap_or_default();
                let prefix = kind.map(|k| format!("{k}-")).unwrap_or_default();
                let table = if scope.is_empty() && prefix.is_empty() {
                    String::new()
                } else {
                    format!("[{scope}{prefix}dependencies]\n")
                };
                let bad = format!("{base}{table}hidden = {{ package = '{name}', version = '1' }}");
                assert!(check_tables(path, &toml::from_str(&bad).unwrap()).is_err());
            }
        }
    }
    for dep in [
        Dep {
            features: vec!["encode".into()],
            ..reader.clone()
        },
        Dep {
            path: None,
            ..reader.clone()
        },
        Dep {
            rename: Some("other".into()),
            ..reader.clone()
        },
    ] {
        assert!(!edge(p, &dep));
    }
}

#[test]
fn offline_capabilities_have_one_exact_owner() {
    let graph = workspace_graph();
    let tool = &graph[shader::COMPILER];
    for d in tool.dependencies.iter().filter(|d| d.name != "serde_json") {
        assert!(edge(tool, d));
        for p in graph.values().filter(|p| p.name != tool.name) {
            let allowed = if extensions::candidate(&p.name) {
                extensions::edge(p, d)
            } else {
                edge(p, d)
            };
            assert!(!allowed, "{} -> {}", p.name, d.name);
        }
        for bad in [
            Dep {
                target: Some("cfg(any())".into()),
                ..d.clone()
            },
            Dep {
                rename: Some("hidden".into()),
                ..d.clone()
            },
            Dep {
                kind: Some("dev".into()),
                ..d.clone()
            },
            Dep {
                kind: Some("build".into()),
                ..d.clone()
            },
            Dep {
                optional: true,
                ..d.clone()
            },
            Dep {
                features: vec!["wgsl-out".into()],
                ..d.clone()
            },
            Dep {
                uses_default_features: true,
                ..d.clone()
            },
        ] {
            assert!(!edge(tool, &bad));
        }
    }
    for feature in ["portable", "encode"] {
        let mut owner = graph["pipit-sdl"].clone();
        let mut reader = owner
            .dependencies
            .iter()
            .find(|d| d.name == "pipit-pshd")
            .unwrap()
            .clone();
        reader.rename = Some("alias".into());
        owner
            .features
            .insert("hidden".into(), vec![format!("alias?/{feature}")]);
        assert!(!edge(&owner, &reader));
    }
}

#[test]
fn handles_are_exclusive_to_window_and_the_alternate_backend() {
    let g = workspace_graph();
    let sdl = &g["pipit-sdl"];
    let dep = sdl
        .dependencies
        .iter()
        .find(|d| d.name == graphics::RWH)
        .unwrap();
    let required = Dep {
        optional: false,
        ..dep.clone()
    };
    for p in g.values() {
        assert_eq!(edge(p, dep), p.name == "pipit-sdl", "{}", p.name);
        assert_eq!(edge(p, &required), p.name == "pipit-wgpu", "{}", p.name);
    }
    for gate in ["audio", "default", "gpu", "full", "hidden"] {
        let mut p = sdl.clone();
        p.features
            .entry(gate.into())
            .or_default()
            .push("dep:raw-window-handle".into());
        assert!(!edge(&p, dep));
    }
    let path = "crates/pipit-sdl/Cargo.toml";
    let manifest = fs::read_to_string(Path::new("../..").join(path)).unwrap();
    for gate in ["window", "audio"] {
        let bad = manifest.replace(&format!("{gate} = ["), &format!("{gate} = [\"gpu\", "));
        assert!(check_tables(path, &toml::from_str(&bad).unwrap()).is_err());
    }
}

#[test]
fn extension_is_not_a_core_dev_escape() {
    let graph = workspace_graph();
    for owner in graph
        .values()
        .filter(|p| p.name != "pipit-engine" && (pipit(&p.name) || tool(&p.name)))
    {
        for kind in [Some("dev"), Some("build"), None] {
            let d = Dep {
                name: "pipit-ui".into(),
                rename: Some("parser".into()),
                kind: kind.map(String::from),
                target: Some("cfg(windows)".into()),
                ..Default::default()
            };
            assert!(!edge(owner, &d), "{} -> pipit-ui ({kind:?})", owner.name);
        }
    }
}

#[test]
fn core_rejects_foreign_edges_in_every_table() {
    let graph = workspace_graph();
    for owner in graph.values().filter(|p| pipit(&p.name) || tool(&p.name)) {
        for kind in [None, Some("dev"), Some("build")] {
            for optional in [false, true] {
                let d = Dep {
                    name: "pipit-foreign".into(),
                    rename: Some("local".into()),
                    optional,
                    kind: kind.map(String::from),
                    target: Some("cfg(windows)".into()),
                    ..Default::default()
                };
                assert!(!edge(owner, &d), "{}", owner.name);
            }
        }
    }
}

#[test]
fn direct_facade_edges_reject_each_field_independently() {
    for (owner, allowed, denied) in [(
        "pipit-full",
        "pipit-core",
        "pipit-engine pipit-2d pipit-foreign pipit-shaderc bevy_ecs wgpu naga winit cpal rodio serde",
    )] {
        let p = Package {
            name: owner.into(),
            ..Default::default()
        };
        let mut d = Dep {
            name: allowed.into(),
            ..Default::default()
        };
        assert!(edge(&p, &d), "{owner} -> {allowed}");
        for name in denied.split_whitespace() {
            d.name = name.into();
            assert!(!edge(&p, &d), "{owner} -> {name}");
        }
        d.name = allowed.into();
        d.optional = true;
        assert!(!edge(&p, &d));
        d.optional = false;
        for kind in ["dev", "build"] {
            d.kind = Some(kind.into());
            assert!(!edge(&p, &d));
        }
        d.kind = None;
        d.uses_default_features = true;
        assert!(!edge(&p, &d));
        d.uses_default_features = false;
        assert!(edge(&p, &d));
    }
}

#[test]
fn native_bridges_require_exact_forwarding_even_through_aliases() {
    for (owner, name, from, to) in [("pipit-full", "pipit-sdl", "sdl", "full")] {
        let mut p = Package {
            name: owner.into(),
            ..Default::default()
        };
        let mut d = Dep {
            name: name.into(),
            rename: Some("bridge".into()),
            ..Default::default()
        };
        if owner == "pipit-full" {
            p.features.insert("native".into(), vec!["sdl".into()]);
        }
        p.features.insert(from.into(), vec![format!("bridge/{to}")]);
        p.features.insert("hidden".into(), vec![]);
        assert!(edge(&p, &d), "{owner} -> {name}");
        for alias in [
            from.to_owned(),
            format!("bridge/{to}"),
            format!("bridge?/{to}"),
            "bridge/default".into(),
            "bridge/audio".into(),
        ] {
            p.features.insert("hidden".into(), vec![alias.clone()]);
            assert!(!edge(&p, &d), "{owner} -> {name}: hidden -> {alias}");
        }
        p.features.remove("hidden");
        if owner == "pipit-full" {
            p.features.insert("hidden".into(), vec!["native".into()]);
            assert!(!edge(&p, &d));
            p.features.remove("hidden");
        }
        assert!(edge(&p, &d));
        d.features.push(to.into());
        assert!(!edge(&p, &d));
        d.features.clear();
        p.features
            .insert(from.into(), vec![format!("bridge?/{to}")]);
        assert!(!edge(&p, &d));
        p.features
            .insert(from.into(), vec!["bridge/default".into()]);
        assert!(!edge(&p, &d));
        p.features.remove(from);
        assert!(!edge(&p, &d));
    }
}

#[test]
fn flow_is_an_exclusive_opt_in() {
    let mut p = workspace_graph()["pipit-engine"].clone();
    let mut dep = p
        .dependencies
        .iter()
        .find(|d| d.name == "pipit-flow")
        .unwrap()
        .clone();
    assert!(edge(&p, &dep));
    dep.optional = false;
    assert!(!edge(&p, &dep));
    dep.optional = true;
    for flag in [
        "flow",
        "dep:pipit-flow",
        "pipit-flow/default",
        "pipit-flow?/default",
    ] {
        p.features.insert("hidden".into(), vec![flag.into()]);
        assert!(!edge(&p, &dep), "{flag}");
    }
    p.features.remove("hidden");
    dep.rename = Some("events".into());
    assert!(!edge(&p, &dep));
    let flow = Package {
        name: "pipit-flow".into(),
        ..Default::default()
    };
    for (name, ok) in [("ron", true), ("bevy_ecs", false)] {
        assert_eq!(
            edge(
                &flow,
                &Dep {
                    name: name.into(),
                    kind: Some("dev".into()),
                    ..Default::default()
                }
            ),
            ok
        );
    }
}

#[test]
fn include_boundary_even_with_host_files_present() {
    let check = |s: &str| {
        isolation(
            &Files::from([
                ("crates/pipit-engine/src/lib.rs".into(), s.into()),
                ("crates/pipit-engine/README.md".into(), String::new()),
                ("outside".into(), String::new()),
            ]),
            &Graph::new(),
            &[],
        )
    };
    check(r#"#![doc = include_str!("../README.md")] // include!("missing")"#).unwrap();
    check(r#"fn f() { use std::include_str; let _ = include_str!("../README.md"); }"#).unwrap();
    check(r#"wrap!(include_str!("../README.md"));"#).unwrap();
    check(r#"#[doc = include_str!("../README.md")] fn f(include: bool) { if !(include) {} }"#)
        .unwrap();
    check(r#"fn f() { let include = 1; let _ = include; assert!(s.contains("include_str")); }"#)
        .unwrap();
    for arg in [
        "import!(use core::{r#include as splice});",
        "macro_rules! m { ($x:ident) => { use std::$x as embed; }; } m!(include_str);",
        r#"macro_rules! call { ($m:ident) => { $m!("../README.md") }; } call!(include_str);"#,
        "wrap!(r#include_bytes);",
        "macro_rules! m { () => { use std::include_str; }; }",
        "mod inner { fn f() { let _ = wrap![{r#include_str}]; } }",
        "fn f() { macro_rules! m { () => { include_bytes }; } }",
        "wrap! { mod inner { const NAME: &str = include_str; } }",
        "#[doc = wrap!(include_str)] mod inner {}",
    ] {
        let error = check(arg).unwrap_err();
        assert!(
            format!("{error:#}").contains("forbidden include identifier inside macro"),
            "{arg}: {error:#}"
        );
    }
    for arg in [
        r#"include_str!("../../../outside");"#,
        r#"wrap!(::core::include_bytes! [r"../../../outside"]);"#,
        "macro_rules! m { ($p:literal) => { include_str!($p) }; }",
        r#"include!(concat!("../", "file.rs"));"#,
        r#"include_str!("../missing");"#,
        r#"pub use ::std::include as splice;"#,
        r#"pub(crate) use other::{include_bytes};"#,
        r#"mod inner { use core::{include_bytes as raw, include_str as embed}; }"#,
        r#"fn f() { if true { use other::{nested::{r#include as export}}; } }"#,
        r#"fn f() { let _ = || { use std::include_str::{self as embed}; }; }"#,
        r#"use std::{self, *};"#,
        r#"use ::core::prelude::rust_2021::*;"#,
        r#"fn f() { { #[cfg_attr(unix, doc = stringify!([[u8; 4]; 2]), cfg_attr(test, path="../../../outside"))] mod m; } }"#,
        r#"wrap! { #[path="../../../outside"] mod m; }"#,
        r#"fn f() { wrap! { (path = "../../../outside") } }"#,
        r#"fn f() { let _ = wrap!([#[path="../../../outside"]]); }"#,
        r#"fn f() { wrap!(use std::include_str as embed;); }"#,
        "fn invalid(",
    ] {
        assert!(check(arg).is_err(), "{arg}");
    }
}

#[test]
fn retired_devices_are_never_optional_edges() {
    for owner in ["pipit-2d", "pipit-window"] {
        let p = &workspace_graph()[owner];
        for name in [
            "bevy_app",
            "bevy_input",
            "wgpu",
            "winit",
            "naga",
            "cpal",
            "rodio",
        ] {
            for kind in [None, Some("dev"), Some("build")] {
                let d = Dep {
                    name: name.into(),
                    kind: kind.map(str::to_owned),
                    optional: true,
                    rename: Some("dormant".into()),
                    target: Some("cfg(unix)".into()),
                    ..Default::default()
                };
                assert!(!edge(p, &d));
            }
        }
    }
}
#[test]
fn no_native_escape_in_examples_or_tests() {
    let path = "crates/pipit-headless/examples/test.rs";
    for src in ["unsafe extern \"C\" {}", "// bevy_app", "extern fn f() {}"] {
        let files = Files::from([(path.into(), src.into())]);
        assert!(isolation(&files, &Graph::new(), &[]).is_err());
    }
}

#[test]
fn dormant_legacy_aliases_cannot_bypass_their_gate() {
    let mut graph = workspace_graph().clone();
    for (owner, gate, dep) in [("pipit-2d", "sdl", "pipit-sdl")] {
        let p = graph.get_mut(owner).unwrap();
        let d = p.dependencies.iter().find(|d| d.name == dep).unwrap();
        assert!(edge(p, d), "{owner} -> {dep}");
        for leak in [
            gate.into(),
            format!("{dep}/default"),
            format!("{dep}?/default"),
        ] {
            p.features.insert("hidden".into(), vec![leak.clone()]);
            assert!(!edge(p, d), "{owner} -> {leak}");
            p.features.remove("hidden");
        }
        if d.optional {
            for leak in [format!("dep:{dep}"), dep.into()] {
                p.features.insert("hidden".into(), vec![leak.clone()]);
                assert!(!edge(p, d), "{owner} -> {leak}");
                p.features.remove("hidden");
            }
        }
    }
}
