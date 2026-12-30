use super::*;
fn sample(name: &str, n: usize) -> String {
    (0..n)
        .map(|i| format!("let {name}{i} = {name} + 42;\n"))
        .collect()
}
fn measure_files(pairs: &[(&str, &str)]) -> [Budget; 2] {
    let f: Files = pairs
        .iter()
        .map(|(p, s)| (p.to_string(), s.to_string()))
        .collect();
    let paths = ["src/lib.rs", "crates/x/src/lib.rs"]
        .into_iter()
        .filter(|&p| f.contains_key(p))
        .map(String::from)
        .collect();
    let roots = arch::TargetRoots {
        paths,
        ..Default::default()
    };
    domains(&f, &roots).unwrap().map(|g| measure(g).0)
}
fn production(a: &str, b: &str) -> Budget {
    let [prod, _] = measure_files(&[("src/0.rs", a), ("src/1.rs", b)]);
    prod
}
#[test]
fn fingerprints_counts_and_line_union() {
    let a = sample("left", 8);
    let b = sample("right", 8);
    let cap = production(&a, &b);
    assert_eq!(cap.covered, 16);
    let [extension, _] = measure_files(&[
        ("extensions/product/crates/inner/src/lib.rs", &a),
        ("crates/x/src/lib.rs", &b),
    ]);
    assert_eq!(extension, cap);
    assert_eq!(cap, production(&format!("{a}{b}"), ""));
    assert_eq!(production(&sample("a", 20), &sample("b", 20)).covered, 40);
    assert!(
        production(&sample("a", 7), &sample("b", 7))
            .windows
            .is_empty()
    );
    for diff in [
        b.replace('+', "-"),
        b.replacen("right +", "right0 +", 1),
        b.replacen("let", "return", 1),
        b.replacen(';', ";\n}", 1),
    ] {
        assert!(production(&a, &diff).windows.is_empty(), "{diff}");
    }
    for same in [
        b.replacen(';', "; // ok", 1),
        b.replace("42", r###"r##"//not a comment"##"###),
        b.replace("42", "'x'"),
        format!("fn unique(){{dispatch();}}\n{b}"),
        format!("// #[cfg(test)] mod test;\n{b}"),
    ] {
        assert_eq!(production(&a, &same), cap);
    }
    let extra = production(&a, &format!("{b}{b}"));
    let other = production(&a.replace('+', "*"), &b.replace('+', "*"));
    let lines = production(&a, &b.replace(" = ", "\n = "));
    for bad in [extra, other, lines] {
        assert!(bounded(&bad, &cap, &BTreeMap::new()).is_err());
    }
    assert!(
        domains(
            &Files::from([(
                "src/lib.rs".into(),
                format!("#[cfg(test)] mod t {{\n// dup-allow: generated\n{a}}}")
            )]),
            &Default::default()
        )
        .is_err()
    );
}
#[test]
fn independent_domains_and_cfgs() {
    let a = sample("left", 8);
    let b = sample("right", 8);
    let cap = production(&a, &b);
    let run = |path: &str, s: &str| measure_files(&[(path, s), ("tests/check.rs", &b)]);
    assert_eq!(
        run("src/lib.rs", &a),
        [Budget::default(), Budget::default()]
    );
    for path in [
        "tests/benchmark.rs",
        "examples/benchmark/main.rs",
        "examples/verify/check.rs",
        "crates/x/tests/foo.rs",
        "crates/x/examples/foo.rs",
        "extensions/product/tests/foo.rs",
        "extensions/product/crates/inner/examples/foo.rs",
    ] {
        assert_eq!(run(path, &a)[1], cap, "{path}");
    }
    for (root, name) in [("src", "tests"), ("crates/x/src", "model_tests")] {
        let measured = measure_files(&[
            (
                &format!("{root}/lib.rs"),
                &format!("#[cfg(test)] mod {name};"),
            ),
            (&format!("{root}/{name}.rs"), &a),
            ("tests/check.rs", &b),
        ]);
        assert_eq!(measured[1], cap, "{name}");
    }
    for attr in [
        "#[cfg(test)]",
        "# [ cfg ( test ) ]",
        r#"#[cfg(all(test, feature="a"))]"#,
    ] {
        for item in ["mod unit", "fn unit()"] {
            assert_eq!(
                run(
                    "src/lib.rs",
                    &format!("fn live(){{}}\n{attr} {item} {{\n{a}}}\n")
                )[1],
                cap
            );
        }
        assert_eq!(
            measure_files(&[
                ("src/lib.rs", &format!("{attr} mod model;")),
                ("src/model.rs", &a),
                ("examples/gpu.rs", &b)
            ])[1],
            cap
        );
    }
    for (cfg, index) in [
        (r#"any(test, feature="test-support")"#, Some(1)),
        (r#"any(test, feature="client")"#, Some(0)),
        ("any(test,kani)", None),
    ] {
        let text = format!("#[cfg({cfg})] fn sample() {{\n{a}}}\n");
        for (i, path) in ["src/other.rs", "tests/other.rs"].into_iter().enumerate() {
            let measured = measure_files(&[("src/lib.rs", &text), (path, &b)]);
            assert_eq!(!measured[i].windows.is_empty(), index == Some(i), "{cfg}");
        }
    }
    for suffix in [", live:u8 }", ", }", " }"] {
        let src = format!(
            "struct Data {{ #[cfg(test)] pub(crate) probe: Result<(u8,u8),E>{suffix}\nfn live(){{\n{a}}}\n"
        );
        let [prod, tests] = split(&src, &source::masked(&src, Some(b'0')));
        assert!(prod.contains("fn live") && !prod.contains("probe"));
        assert!(tests.contains("probe") && !tests.contains("fn live"));
        assert_eq!(prod.matches('}').count(), 2);
    }
}
#[test]
fn production_modules_can_have_test_names() {
    let a = sample("left", 8);
    let b = sample("right", 8);
    let cap = production(&a, &b);
    for (decl, domain) in [
        ("pub mod smoke_tests;", 0),
        ("#[cfg(test)] pub mod smoke_tests;", 1),
        (
            "#[cfg(test)] mod smoke_tests; include!(\"smoke_tests.rs\");",
            0,
        ),
    ] {
        let budgets = measure_files(&[
            ("src/lib.rs", decl),
            ("src/smoke_tests.rs", &a),
            ("src/other.rs", &b),
            ("tests/reference.rs", &b),
        ]);
        assert_eq!(budgets[domain], cap, "{decl}");
        assert_eq!(budgets[1 - domain], Budget::default(), "{decl}");
    }
}
#[test]
fn target_roots_and_ordinary_modules_have_distinct_layouts() {
    let a = sample("left", 8);
    let b = sample("right", 8);
    let cap = production(&a, &b);
    for (host, base, target) in [
        ("src/bin/host.rs", "src/bin", true),
        ("src/server/entry.rs", "src/server", true),
        ("src/bin/host.rs", "src/bin/host", false),
        ("src/server/main.rs", "src/server/main", false),
        ("src/server/mod.rs", "src/server", false),
    ] {
        let roots = if target {
            [host.to_owned()].into()
        } else {
            arch::TargetRoots::default()
        };
        let child = format!("{base}/checks/menu-v2_tests.rs");
        let rel = child
            .strip_prefix(host.rsplit_once('/').unwrap().0)
            .unwrap()
            .trim_start_matches('/');
        let probe = format!(r#"#[cfg(test)] #[path="{rel}"] mod probe;"#);
        let live = r#"#[cfg(not(test))] mod checks { #[path="menu-v2_tests.rs"] mod menu; }"#;
        for (decl, domain) in [
            (probe.clone(), 1),
            (format!("{probe}\n{live}"), 0),
            (format!("{live}\n{probe}"), 0),
        ] {
            let files = Files::from([
                (host.to_owned(), decl.clone()),
                (child.clone(), a.clone()),
                ("src/other.rs".into(), b.clone()),
                ("tests/reference.rs".into(), b.clone()),
            ]);
            let budgets = domains(&files, &roots).unwrap().map(|g| measure(g).0);
            assert_eq!(budgets[domain], cap, "{host}: {decl}");
            assert_eq!(budgets[1 - domain], Budget::default());
        }
    }
}
#[test]
fn target_can_also_be_an_ordinary_module() {
    let host = "src/bin/host_tests.rs";
    let child = "src/bin/host_tests/checks.rs";
    let mut files = Files::from([
        (
            "src/bin/mod.rs".into(),
            r#"mod host_tests; #[cfg(test)] #[path="host_tests/checks.rs"] mod probe;"#.into(),
        ),
        (host.into(), "mod checks;".into()),
        ("src/bin/checks.rs".into(), String::new()), // Cargo target layout
        (child.into(), String::new()),
    ]);
    let roots = [host.to_owned()].into();
    assert!(fixtures(&files, &roots).is_empty());
    files.insert(
        "src/bin/mod.rs".into(),
        r#"#[cfg(test)] #[path="host_tests.rs"] mod test_host;
           #[cfg(test)] #[path="host_tests/checks.rs"] mod probe;"#
            .into(),
    );
    assert_eq!(fixtures(&files, &roots), [child.to_owned()].into());
}
#[test]
fn traverse_outside_scan_domain_without_guessing_layouts() {
    let roots = ["entry.rs".to_owned()].into();
    let leaf = "src/shared_tests.rs";
    let inputs = Files::from([(leaf.to_owned(), String::new())]);
    let probe = r#"#[cfg(test)] #[path="src/shared_tests.rs"] mod probe;"#;
    let mut snapshot = Files::from([
        ("bridge.rs".into(), "mod middle;".into()),
        (
            "bridge/middle/mod.rs".into(),
            r#"#[path="../../alt/start.rs"] mod start;"#.into(),
        ),
        ("alt/start.rs".into(), "mod next;".into()),
        (
            "alt/next.rs".into(),
            r#"#[path="../src/shared_tests.rs"] mod shared;"#.into(),
        ),
    ]);
    for (decl, test_only) in [
        ("#[cfg(test)] mod bridge;", true),
        ("mod bridge;", false),
        ("mod missing;", false),
        (r#"#[path="../outside.rs"] mod outside;"#, false),
        (r#"#[path="alt/start.rs"] mod direct;"#, false),
    ] {
        snapshot.insert("entry.rs".into(), format!("{probe} {decl}"));
        assert_eq!(
            fixtures_in(&inputs, &roots, &snapshot).contains(leaf),
            test_only,
            "{decl}"
        );
    }
    // A cycle must terminate without hiding the other outgoing edge.
    snapshot
        .get_mut("alt/next.rs")
        .unwrap()
        .push_str(r#" #[path="start.rs"] mod back;"#);
    assert!(!fixtures_in(&inputs, &roots, &snapshot).contains(leaf));
}

#[test]
fn test_and_live_layouts_of_the_same_bridge_do_not_leak() {
    let roots = ["entry.rs".to_owned()].into();
    let mut files = Files::from([
        ("bridge.rs".into(), "mod nested;".into()),
        ("bridge/nested.rs".into(), String::new()),
        ("nested.rs".into(), String::new()),
    ]);
    for (decl, expected) in [
        (
            r#"mod bridge; #[cfg(test)] #[path="bridge.rs"] mod probe;"#,
            "nested.rs",
        ),
        (
            r#"#[cfg(test)] mod bridge; #[path="bridge.rs"] mod live;"#,
            "bridge/nested.rs",
        ),
    ] {
        files.insert("entry.rs".into(), decl.into());
        assert_eq!(fixtures(&files, &roots), [expected.to_owned()].into());
    }
}
#[test]
fn overrides_and_inline_production_declarations() {
    for (decl, test) in [
        (
            "#[cfg(test)] #[path=\"fixtures/nested/../board.rs\"] mod shared;",
            true,
        ),
        ("#[cfg(test)] mod fixtures { mod board; }", true),
        (
            "mod fixtures { mod board; } #[cfg(test)] #[path=\"fixtures/board.rs\"] mod shared;",
            false,
        ),
        (
            "#[cfg(test)] #[path=\"fixtures/board.rs\"] mod shared; #[cfg(not(test))] #[path=\"fixtures/board.rs\"] mod live;",
            false,
        ),
    ] {
        let files = Files::from([
            ("src/lib.rs".into(), decl.into()),
            ("src/fixtures/board.rs".into(), String::new()),
        ]);
        assert_eq!(
            fixtures(&files, &["src/lib.rs".into()].into()).contains("src/fixtures/board.rs"),
            test,
            "{decl}"
        );
    }
}
#[test]
fn inline_ancestors_and_shared_paths() {
    let a = sample("left", 8);
    let b = sample("right", 8);
    let cap = production(&a, &b);
    let child = "src/checks/nested/smoke_tests.rs";
    for (extra, domain) in [
        ("", 1),
        (r#"#[path="checks/nested/smoke_tests.rs"] mod shared;"#, 0),
        (r#"include!("checks/nested/smoke_tests.rs");"#, 0),
    ] {
        let root =
            format!("#[cfg(test)] mod checks {{ pub mod nested {{ mod smoke_tests; }} }} {extra}");
        let budgets = measure_files(&[
            ("src/lib.rs", &root),
            (child, &a),
            ("src/live.rs", &b),
            ("tests/unit.rs", &b),
        ]);
        assert_eq!(budgets[domain], cap, "{extra}");
        assert_eq!(budgets[1 - domain], Budget::default(), "{extra}");
    }
}
#[test]
fn inline_path_selects_the_child_directory() {
    let a = sample("left", 8);
    let b = sample("right", 8);
    let cap = production(&a, &b);
    let probe = r#"#[cfg(test)] mod checks { #[path = "board.rs"] mod probe; }"#;
    for (extra, domain) in [
        ("", 1),
        (
            r#"#[path = "checks"] pub mod live { #[path = "board.rs"] pub mod menu; }"#,
            0,
        ),
        (r##"#[path = r#"./checks"#] mod live { mod board; }"##, 0),
        (
            r#"#[path /* dir */ = "ch\x65cks"] mod live { mod board; }"#,
            0,
        ),
        (
            r#"#[path="."] mod live { #[path="checks"] mod nested { mod board; } }"#,
            0,
        ),
        (r#"#[path=concat!("checks")] mod live { mod board; }"#, 0),
        (r#"#[path="checks/entry.rs"] mod entry;"#, 0),
        (
            r#"#[cfg_attr(unix, path="checks")] mod live { mod board; }"#,
            0,
        ),
        (
            r#"#[cfg(test)] #[path="checks"] mod second { mod board; }"#,
            1,
        ),
    ] {
        let budgets = measure_files(&[
            ("src/lib.rs", &format!("{probe}\n{extra}")),
            ("src/checks/board.rs", &a),
            ("src/checks/entry.rs", "mod board;"),
            ("src/live_copy.rs", &b),
            ("tests/unit.rs", &b),
        ]);
        assert_eq!(budgets[domain], cap, "{extra}");
        assert_eq!(budgets[1 - domain], Budget::default(), "{extra}");
    }
}
#[test]
fn reflow_and_tables() {
    for n in [10, 11, 12] {
        let a: String = (0..n).map(|i| format!("p += {i};\n")).collect();
        let b = a.replace("p +=", "renamed\n +=").replace(";\n", "; ");
        for budget in [production(&a, &b), production(&format!("{a}{b}"), "")] {
            assert!(bounded(&budget, &production(&a, ""), &BTreeMap::new()).is_err());
        }
    }
    let logic = "let mut total = start;\nlet limit = cap.max(1);\nfor item in values {\nlet amount = item.value();\nif amount > limit {\ntotal += clamp(amount, limit);\ncontinue;\n}\ntotal -= amount;\ntrack(total);\n}\nfinish(total);\n";
    let wrapped = logic
        .replace("total", "sum")
        .replace("amount", "weight")
        .replace("item", "entry")
        .replace("clamp(weight, limit)", "clamp(\nweight,\nlimit,\n)")
        .replace(";\n", "; ")
        .replace(" += ", "\n+=\n");
    assert_eq!(
        production(logic, &wrapped).windows,
        production(logic, logic).windows
    );
    for data in [
        format!("const TABLE:&[&str]=&[\n{}];", "\"word\",\n".repeat(40)),
        format!(
            "macro_rules! table {{ ($reg:ident) => {{ $reg! {{\n{} }} }}; }}",
            "(\"type\",\"name\",\"signature\",handler);\n".repeat(40)
        ),
        "#[cfg(feature=\"build\")] pub mod data;\n".repeat(40),
        format!("#[cfg(kani)] fn proof() {{ {} }}", sample("x", 8)),
    ] {
        assert!(production(&data, &data).windows.is_empty());
        assert!(
            !production(&format!("{data}\n{logic}"), &wrapped)
                .windows
                .is_empty()
        );
    }
}

#[test]
fn production_benchmark_is_not_a_fixture() {
    let root = "extensions/product/src/lib.rs";
    let child = "extensions/product/src/benchmark.rs";
    let roots = arch::TargetRoots::from([root.into()]);
    let mut files = Files::from([
        (root.into(), "pub mod benchmark;".into()),
        (
            child.into(),
            format!("pub fn big() {{\n{}}}", sample("n", 601)),
        ),
    ]);
    let coverage = |files: &Files| {
        measure(domains(files, &roots).unwrap().into_iter().next().unwrap())
            .0
            .covered
    };
    for (attr, production) in [
        ("", true),
        ("#[cfg_attr(any(), doc = stringify!(#[cfg(test)]))]", true),
        (r#"#[cfg(any(test, feature = "nonexistent"))]"#, true),
        (r#"#[cfg(any(test, feature = "test-support"))]"#, true),
        ("#[cfg_attr(unix, cfg(test))]", true),
        ("#[cfg(any())]", true),
        ("#[cfg(not(not(test)))]", true),
        ("#[cfg(test)]", false),
        ("#[cfg(all(test, unix))]", false),
        ("#[cfg(all(unix, any(test, all(windows, test))))]", false),
    ] {
        let inline = format!("{attr} mod benchmark {{ fn run() {{ work(); }} }}");
        let [prod, _] = split(&inline, &source::masked(&inline, Some(b'0')));
        assert_eq!(prod.contains("work()"), production, "{inline}");
        assert_eq!(
            source::live_source(&inline).contains("work()"),
            production,
            "{inline}"
        );
        for decl in [
            format!("{attr} pub mod benchmark;"),
            format!(r#"{attr} #[path="."] mod outer {{ mod benchmark; }}"#),
            format!("fn probe() {{ if true {{ {attr} mod benchmark; }} }}"),
        ] {
            files.insert(root.into(), decl.clone());
            let limits = sizes(&Production::new(&files, &roots).code);
            assert_eq!(limits.contains_key(child), production, "{decl}");
            assert_eq!(
                limits.contains_key(&format!("{child}::big")),
                production,
                "{decl}"
            );
            assert_eq!(coverage(&files) > 0, production, "{decl}");
        }
    }
}
