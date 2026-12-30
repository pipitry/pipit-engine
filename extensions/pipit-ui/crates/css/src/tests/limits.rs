use super::*;

#[test]
fn var_expansion_byte_budget_stops_exponential_blowup_without_oom() {
    let root_style = resolve_chain_root("xxxxxxxx", 2, " ", "div { font-family: var(--v16); }");

    // Every resolved variable obeys MAX_VAR_EXPANDED_BYTES; exponential tail is dropped safely.
    for val in root_style.custom_vars.values() {
        assert!(val.len() <= crate::resolve::MAX_VAR_EXPANDED_BYTES);
    }
    assert!(
        !root_style.custom_vars.contains_key("--v16"),
        "exponential var chain must be intercepted by byte budget"
    );

    // Public expand_vars also enforces the byte budget safely.
    let mut vars = std::collections::BTreeMap::new();
    vars.insert("--a".to_owned(), "1234567890".repeat(30));
    vars.insert("--b".to_owned(), "var(--a) var(--a) var(--a)".to_owned());
    vars.insert("--c".to_owned(), "var(--b) var(--b) var(--b)".to_owned());
    vars.insert("--d".to_owned(), "var(--c) var(--c) var(--c)".to_owned());
    let expanded = crate::resolve::expand_vars("var(--d)", &vars, 0);
    assert!(expanded.len() <= crate::resolve::MAX_VAR_EXPANDED_BYTES);
}

#[test]
fn lexer_and_oklch_reject_non_finite_overflows_and_gradient_angle_tolerance_matches() {
    let non_finite_cases = [
        "div { width: 99999999999999999999999999999999999999999px; }",
        "div { opacity: 99999999999999999999999999999999999999999; }",
        "div { color: oklch(0.5 0.1 1e37rad); }",
        "div { color: oklch(0.5 0.1 1e37turn); }",
        "div { color: oklch(1e20 1e20 0deg); }",
    ];
    for css in non_finite_cases {
        let err = parse_stylesheet(css, "finite.css")
            .expect_err(&format!("expected non-finite error for: {css}"));
        assert_eq!(err.loc.file, "finite.css");
    }

    // Shared AXIS_ALIGNED_EPS (1e-2) accepts 359.999deg and -0.001deg consistently.
    assert!(crate::is_axis_aligned_angle(359.999));
    assert!(crate::is_axis_aligned_angle(-0.001));
    assert!(!crate::is_axis_aligned_angle(45.0));
    assert!(
        parse_stylesheet(
            "div { background-image: linear-gradient(359.999deg, #ff0000, #00ff00, #0000ff); }",
            "grad.css"
        )
        .is_ok()
    );
    assert!(
        parse_stylesheet(
            "div { background-image: linear-gradient(-0.001deg, #ff0000 10%, #0000ff 90%); }",
            "grad.css"
        )
        .is_ok()
    );
}

#[test]
fn var_expansion_step_budget_and_cache_stop_zero_byte_exponential_blowup() {
    use crate::var_expand::{
        MAX_CASCADE_VAR_STEPS, MAX_VAR_EXPANSION_STEPS, VarBudget, expand_vars_checked,
    };
    use std::collections::BTreeMap;

    // (a) Public expand_vars with 16-level 2-branch and 3-branch zero-byte chains (2^16 / 3^16
    //     uncached scale) must converge in constant bounded steps without CPU blowup.
    for fanout in [2usize, 3usize] {
        let mut vars = BTreeMap::new();
        vars.insert("--v0".to_owned(), String::new());
        for i in 1..=16 {
            let expr = std::iter::repeat_n(format!("var(--v{})", i - 1), fanout)
                .collect::<Vec<_>>()
                .join("");
            vars.insert(format!("--v{i}"), expr);
        }
        // Within depth 16 (14 levels -> 2^14 / 3^14 uncached paths): resolves cleanly via cache.
        let mut budget = VarBudget::single();
        let res14 = expand_vars_checked("var(--v14)", &vars, 0, &mut budget);
        assert_eq!(res14.as_deref(), Some(""));
        assert!(
            budget.steps > 0 && (MAX_VAR_EXPANSION_STEPS - budget.steps) < 160,
            "cached zero-byte chain (fanout={fanout}) should use O(n) steps, remaining={}",
            budget.steps
        );
        // 16-level chain hits depth guard swiftly and returns empty string from public API.
        assert_eq!(crate::resolve::expand_vars("var(--v16)", &vars, 0), "");
    }

    // Uncached step exhaustion: >MAX_VAR_EXPANSION_STEPS independent zero-byte var() calls must
    // terminate immediately at the single-expansion step ceiling.
    let mut vars = BTreeMap::new();
    vars.insert("--e".to_owned(), String::new());
    let many_zero_vars = "var(--e)".repeat(MAX_VAR_EXPANSION_STEPS);
    let mut single_budget = VarBudget::single();
    assert_eq!(
        expand_vars_checked(&many_zero_vars, &vars, 0, &mut single_budget),
        None
    );
    assert_eq!(single_budget.steps, 0);
    assert_eq!(crate::resolve::expand_vars(&many_zero_vars, &vars, 0), "");

    // Token-spliced var() construction must not trigger secondary expansion recursion.
    let mut splice_vars = BTreeMap::new();
    splice_vars.insert("--p1".to_owned(), "va".to_owned());
    splice_vars.insert("--p2".to_owned(), "r(--secret)".to_owned());
    splice_vars.insert("--spliced".to_owned(), "var(--p1)var(--p2)".to_owned());
    splice_vars.insert("--secret".to_owned(), "expanded".to_owned());
    assert_eq!(
        crate::resolve::expand_vars("var(--spliced)", &splice_vars, 0),
        "var(--secret)"
    );

    // (b) Stylesheet `--v0: !important;` zero-byte multi-branch cascade converges quickly, and
    //     standard properties with empty `!important` value are rejected cleanly.
    let root_style = resolve_chain_root("!important", 3, "", "div { width: var(--v16, 48px); }");
    assert_eq!(
        root_style.custom_vars.get("--v0").map(String::as_str),
        Some("")
    );
    assert_eq!(
        root_style.custom_vars.get("--v14").map(String::as_str),
        Some("")
    );
    assert!(
        parse_stylesheet("div { font-family: !important; }", "bad_imp.css").is_err(),
        "standard property with empty value before !important must be rejected"
    );

    // (c) Normal valid multi-variable cascade with fallbacks and !important remains unaffected.
    let valid_css = r#"
        :root {
            --base: 16px !IMPORTANT;
            --pad: var(--base);
            --accent: #336699;
        }
        div {
            width: var(--missing, 120px);
            padding-top: var(--pad);
            color: var(--accent);
        }
    "#;
    let valid_sheet = parse_stylesheet(valid_css, "valid_vars.css").expect("valid");
    let ctx = StyleContext::default();
    let root_el = plain_el("section", true, None);
    let (r_style, _) =
        StyleResolver::default().resolve(&root_el, &[&valid_sheet], &[], None, &ctx, false);
    let div_el = plain_el("div", false, Some(root_el));
    let (d_style, _) = StyleResolver::default().resolve(
        &div_el,
        &[&valid_sheet],
        &[],
        Some(&r_style),
        &ctx,
        false,
    );
    assert_eq!(ctx.resolve_dimension_px(&d_style.width, 0.0), Some(120.0));
    assert_eq!(
        ctx.resolve_dimension_px(&d_style.padding[0], 0.0),
        Some(16.0)
    );
    assert_eq!(
        d_style.color,
        crate::CssColor::srgba(
            0x33 as f32 / 255.0,
            0x66 as f32 / 255.0,
            0x99 as f32 / 255.0,
            1.0
        )
    );
    const { assert!(MAX_CASCADE_VAR_STEPS >= MAX_VAR_EXPANSION_STEPS) };
}

#[test]
fn local_budget_exhaustion_does_not_poison_shared_var_cache() {
    // `--a` runs alphabetically before `--z-good`, exhausts its per-declaration step budget
    // right while referencing `--z-good`. `--z-good` must NOT be poisoned in `resolved_local`
    // and must resolve cleanly under its own single-declaration budget.
    let burner = "var(--e)".repeat(126);
    let css = format!(
        r#"
        :root {{
            --e: !important;
            --a: {burner} var(--z-good);
            --z-good: var(--z-leaf);
            --z-leaf: 42px;
        }}
        div {{
            width: var(--z-good);
        }}
        "#
    );
    let resolve_root_with = |css_src: &str, name: &str| {
        let s = parse_stylesheet(css_src, name).expect("valid css");
        StyleResolver::default()
            .resolve(
                &plain_el("section", true, None),
                &[&s],
                &[],
                None,
                &StyleContext::default(),
                false,
            )
            .0
    };
    let root_style = resolve_root_with(&css, "budget_cache.css");
    assert!(
        !root_style.custom_vars.contains_key("--a"),
        "over-budget --a must fail cleanly"
    );
    assert_eq!(
        root_style.custom_vars.get("--z-good").map(String::as_str),
        Some("42px"),
        "local step budget exhaustion during --a must not poison --z-good"
    );

    // Same for per-declaration byte budget exhaustion: `--a` fills near MAX_VAR_EXPANDED_BYTES
    // before referencing `--z-big`; `--z-big` must still resolve cleanly on its own turn.
    let big_pad = "x".repeat(1200);
    let css_bytes = format!(
        ":root {{ --pad: {big_pad}; --a: var(--pad) var(--pad) var(--pad) var(--z-big); --z-big: var(--pad); }}"
    );
    let root_bytes = resolve_root_with(&css_bytes, "budget_bytes.css");
    assert!(!root_bytes.custom_vars.contains_key("--a"));
    assert_eq!(
        root_bytes.custom_vars.get("--z-big").map(String::as_str),
        Some(big_pad.as_str()),
        "local byte budget exhaustion during --a must not poison --z-big"
    );
}

#[test]
fn computed_and_inherited_vars_with_literal_var_text_are_never_reexpanded() {
    let css = r#"
        :root { --p1: va; --p2: r(--secret); --spliced: var(--p1)var(--p2); --secret: "LEAKED"; }
        div { --child-copy: var(--spliced); font-family: var(--spliced); }
        span { font-family: var(--child-copy); }
        @keyframes spliced_kf { to { font-family: var(--spliced); } }
    "#;
    let sheet = parse_stylesheet(css, "computed_var.css").expect("valid css");
    let resolve_el = |el: &MockEl, parent: Option<&ComputedStyle>| {
        StyleResolver::default()
            .resolve(el, &[&sheet], &[], parent, &StyleContext::default(), false)
            .0
    };

    let root_el = plain_el("section", true, None);
    let root_style = resolve_el(&root_el, None);
    assert_eq!(
        root_style.custom_vars.get("--spliced").map(String::as_str),
        Some("var(--secret)")
    );

    let div_el = plain_el("div", false, Some(root_el));
    let div_style = resolve_el(&div_el, Some(&root_style));
    assert_eq!(
        div_style
            .custom_vars
            .get("--child-copy")
            .map(String::as_str),
        Some("var(--secret)")
    );
    assert_eq!(div_style.font_family, "var(--secret)");

    let span_el = plain_el("span", false, Some(div_el));
    let span_style = resolve_el(&span_el, Some(&div_style));
    assert_eq!(span_style.font_family, "var(--secret)");

    let decl = &sheet.keyframes("spliced_kf").expect("keyframes").stops[0].declarations[0];
    assert_eq!(
        crate::resolve::resolve_keyframe_decl(decl, &div_style.custom_vars),
        Some(PropertyValue::String("var(--secret)".to_owned()))
    );
}

#[test]
fn nine_slice_border_image_source_and_image_rect_validate_bounds() {
    let ok_css = r#"
        div.filled {
            border-image-source: url("ui/panel.png");
            border-image-slice: 12 16 14 10 fill;
            --pipit-image-rect: 8 16 128 64;
        }
        div.hollow {
            border-image-source: url('ui/frame.png');
            border-image-slice: 8 12;
        }
        div.none {
            border-image-source: none;
        }
    "#;
    let sheet = parse_stylesheet(ok_css, "slice.css").expect("valid nine-slice css");
    let mut filled_el = plain_el("div", false, None);
    filled_el.classes.push("filled".into());
    let (filled, trace) = StyleResolver::default().resolve(
        &filled_el,
        &[&sheet],
        &[],
        None,
        &StyleContext::default(),
        true,
    );
    assert_eq!(filled.border_image_source.as_deref(), Some("ui/panel.png"));
    let ns = filled.nine_slice.expect("nine_slice");
    assert_eq!(
        (ns.top, ns.right, ns.bottom, ns.left, ns.fill),
        (12.0, 16.0, 14.0, 10.0, true)
    );
    let ir = filled.image_rect.expect("image_rect");
    assert_eq!((ir.x, ir.y, ir.width, ir.height), (8.0, 16.0, 128.0, 64.0));
    let trace = trace.expect("trace");
    assert_eq!(
        trace.properties["border-image-source"].final_value,
        "url(\"ui/panel.png\")"
    );
    assert_eq!(
        trace.properties["border-image-slice"].final_value,
        "12 16 14 10 fill"
    );

    let hollow_el = MockEl {
        classes: vec!["hollow".into()],
        ..filled_el.clone()
    };
    let (hollow, _) = StyleResolver::default().resolve(
        &hollow_el,
        &[&sheet],
        &[],
        None,
        &StyleContext::default(),
        false,
    );
    assert_eq!(hollow.border_image_source.as_deref(), Some("ui/frame.png"));
    assert_eq!(
        hollow.nine_slice,
        Some(crate::NineSlice {
            top: 8.0,
            right: 12.0,
            bottom: 8.0,
            left: 12.0,
            fill: false,
        })
    );

    let bad_cases = [
        "div { border-image-source: not-a-url; }",
        "div { border-image-source: url(\"\"); }",
        "div { border-image-slice: -4 8 8 8; }",
        "div { border-image-slice: NaN 8; }",
        "div { border-image-slice: 8 fill fill; }",
        "div { border-image-slice: fill; }",
        "div { border-image-slice: 1 2 3 4 5; }",
        "div { --pipit-image-rect: -1 0 32 32; }",
        "div { --pipit-image-rect: 0 0 0 32; }",
        "div { --pipit-image-rect: 0 0 32 -5; }",
        "div { --pipit-image-rect: 0 0 inf 32; }",
    ];
    for css in bad_cases {
        assert!(
            parse_stylesheet(css, "bad_slice.css").is_err(),
            "expected Err for: {css}"
        );
    }
}

#[test]
fn custom_var_depth_exhaustion_does_not_poison_shared_cache() {
    // --v00 -> --v01 -> ... -> --v18: #123456.
    // BTreeMap resolves --v00 first (hitting depth >= 16), which must NOT poison --v05..--v18.
    let mut css = String::from("div {\n");
    for i in 0..18 {
        css.push_str(&format!("  --v{i:02}: var(--v{:02});\n", i + 1));
    }
    css.push_str("  --v18: #123456;\n");
    css.push_str("  color: var(--v05);\n");
    css.push_str("}\n");

    let sheet = parse_stylesheet(&css, "depth_chain.css").unwrap();
    let el = MockEl {
        tag: "div",
        id: None,
        classes: Vec::new(),
        part: None,
        is_root: false,
        is_host: false,
        pseudos: Vec::new(),
        parent: None,
    };
    let resolver = StyleResolver::default();
    let (style, _) = resolver.resolve(&el, &[&sheet], &[], None, &StyleContext::default(), false);
    assert_eq!(style.custom_vars.get("--v00"), None);
    assert_eq!(
        style.custom_vars.get("--v05").map(String::as_str),
        Some("#123456"),
        "depth exhaustion on --v00 must not poison --v05 in shared resolved_local cache"
    );
    assert_eq!(
        style.custom_vars.get("--v17").map(String::as_str),
        Some("#123456")
    );
    assert_eq!(style.color.to_css_string(), "#123456");
}
