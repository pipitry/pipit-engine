use crate::{
    CssColor, CustomPropertyPlugin, Display, ElementView, PropertyRegistry, PropertyValue,
    PseudoClass, SourceLoc, StyleContext, StyleResolver, TimingFunction,
    computed::{ComputedStyle, interpolate_color, interpolate_transform},
    parse_stylesheet, parse_stylesheet_with_registry,
};
use std::sync::Arc;

#[derive(Clone)]
struct MockEl<'a> {
    tag: &'a str,
    id: Option<&'a str>,
    classes: Vec<String>,
    part: Option<&'a str>,
    is_root: bool,
    is_host: bool,
    pseudos: Vec<PseudoClass>,
    parent: Option<Box<MockEl<'a>>>,
}

impl<'a> ElementView for MockEl<'a> {
    fn tag(&self) -> &str {
        self.tag
    }
    fn id(&self) -> Option<&str> {
        self.id
    }
    fn has_class(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c == class)
    }
    fn classes(&self) -> &[String] {
        &self.classes
    }
    fn part(&self) -> Option<&str> {
        self.part
    }
    fn is_root(&self) -> bool {
        self.is_root
    }
    fn is_host(&self) -> bool {
        self.is_host
    }
    fn has_pseudo(&self, pseudo: PseudoClass) -> bool {
        self.pseudos.contains(&pseudo)
    }
    fn parent(&self) -> Option<Self> {
        self.parent.as_deref().cloned()
    }
}

#[test]
fn fail_fast_rejects_unsupported_properties_values_and_selectors_with_exact_loc() {
    let cases = [
        ("div {\n  float: left;\n}", 2, 3, "float"),
        ("div {\n  clear: both;\n}", 2, 3, "clear"),
        ("div {\n  display: table;\n}", 2, 3, "display"),
        ("div {\n  display: inline-block;\n}", 2, 3, "display"),
        ("div {\n  display: contents;\n}", 2, 3, "display"),
        (
            "div {\n  backdrop-filter: blur(8px);\n}",
            2,
            3,
            "backdrop-filter",
        ),
        ("div {\n  unknown-prop: 10px;\n}", 2, 3, "unknown-prop"),
        ("div:has(.child) {\n  opacity: 1;\n}", 1, 4, ":has"),
    ];
    for (src, line, col, needle) in cases {
        let err = parse_stylesheet(src, "menu.css").expect_err(src);
        assert_eq!(err.loc.file, "menu.css");
        assert_eq!(err.loc.line, line, "err={err}");
        assert_eq!(err.loc.col, col, "err={err}");
        assert!(
            err.to_string().contains(needle),
            "expected '{needle}' in '{err}'"
        );
    }
}

#[test]
fn cascade_vars_calc_env_oklch_and_style_trace_work_end_to_end() {
    let css = r#"
        :root {
            --accent: #ffd665;
            --pad: 12px;
            --pipit-design-canvas: 1280 720;
        }
        section.shell > button.primary {
            display: flex;
            background-color: var(--accent, #ffffff);
            padding: calc(var(--pad) + env(safe-area-inset-top, 4px));
            width: clamp(100px, 50vw, 340px);
            color: oklch(0.8 0.1 90 / 0.9);
            border-bottom: 5px solid rgb(222, 164, 61);
            border-radius: 12px;
            transform: translateY(-5px) scale(1.05);
            transition: background-color 120ms ease-out, transform 120ms cubic-bezier(0.2, 0.8, 0.2, 1);
            border-image-slice: 10 12 14 16;
            --pipit-image-rect: 4 8 64 32;
        }
        section.shell > button.primary:hover {
            background-color: #ffe697;
        }
        @keyframes pulse {
            from { opacity: 0.5; }
            50% { opacity: 1; }
            to { opacity: 0.5; }
        }
    "#;
    let sheet = parse_stylesheet(css, "home.css").expect("valid game css");
    assert_eq!(sheet.keyframes("pulse").unwrap().stops.len(), 3);

    let ctx = StyleContext {
        viewport_width: 1280.0,
        viewport_height: 720.0,
        rem_px: 16.0,
        safe_area: [8.0, 0.0, 0.0, 0.0],
    };
    let resolver = StyleResolver::default();
    let root_el = MockEl {
        tag: "section",
        id: None,
        classes: vec!["shell".into()],
        part: None,
        is_root: true,
        is_host: false,
        pseudos: vec![],
        parent: None,
    };
    let (root_style, _) = resolver.resolve(&root_el, &[&sheet], &[], None, &ctx, false);
    assert_eq!(root_style.design_canvas.unwrap().width, 1280.0);

    let btn_el = MockEl {
        tag: "button",
        id: Some("play"),
        classes: vec!["primary".into()],
        part: None,
        is_root: false,
        is_host: false,
        pseudos: vec![PseudoClass::Hover],
        parent: Some(Box::new(root_el)),
    };
    let (btn_style, trace) =
        resolver.resolve(&btn_el, &[&sheet], &[], Some(&root_style), &ctx, true);
    assert_eq!(btn_style.display, Display::Flex);
    assert_eq!(btn_style.background_color.to_css_string(), "#ffe697");
    assert_eq!(
        ctx.resolve_dimension_px(&btn_style.padding[0], 0.0)
            .unwrap(),
        20.0
    );
    assert_eq!(
        ctx.resolve_dimension_px(&btn_style.width, 1280.0).unwrap(),
        340.0
    );
    assert!((btn_style.transform.translate_y - (-5.0)).abs() < 1e-3);
    assert!((btn_style.transform.scale_x - 1.05).abs() < 1e-3);
    assert_eq!(btn_style.nine_slice.unwrap().left, 16.0);
    assert_eq!(btn_style.image_rect.unwrap().width, 64.0);

    let trace = trace.expect("trace captured");
    let bg = &trace.properties["background-color"];
    assert_eq!(bg.final_value, "#ffe697");
    assert_eq!(bg.winner.as_ref().unwrap().source_file, "home.css");
    assert_eq!(
        bg.winner.as_ref().unwrap().selector,
        "section.shell > button.primary:hover"
    );
    assert_eq!(bg.overridden.len(), 1);
    assert_eq!(bg.overridden[0].selector, "section.shell > button.primary");
}

#[test]
fn custom_property_plugin_and_interpolation_work() {
    struct GlowPlugin;
    impl CustomPropertyPlugin for GlowPlugin {
        fn property_name(&self) -> &str {
            "--game-glow"
        }
        fn parse(&self, raw: &str, loc: &SourceLoc) -> Result<PropertyValue, crate::CssError> {
            let v: f32 = raw.parse().map_err(|_| {
                crate::CssError::new(loc.file.clone(), loc.line, loc.col, "bad --game-glow")
            })?;
            Ok(PropertyValue::Number(v))
        }
    }
    let mut reg = PropertyRegistry::with_builtins();
    reg.register(Arc::new(GlowPlugin));
    assert!(parse_stylesheet_with_registry("div { --game-glow: 0.75; }", "a.css", &reg).is_ok());
    assert!(parse_stylesheet_with_registry("div { --game-glow: nope; }", "a.css", &reg).is_err());

    let c = interpolate_color(CssColor::BLACK, CssColor::WHITE, 0.5);
    assert!((c.r - 0.5).abs() < 1e-4);
    let tf = interpolate_transform(
        ComputedStyle::default().transform,
        crate::ComputedTransform {
            translate_y: -10.0,
            ..Default::default()
        },
        TimingFunction::EaseOut.sample(0.5),
    );
    assert!(tf.translate_y < -5.0 && tf.translate_y > -10.0);
}

#[test]
fn malformed_calc_transform_utf8_and_fail_fast_contracts_never_panic() {
    let invalid_cases = [
        "div { width: calc(1px)junk; }",
        "div { width: calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(calc(1px))))))))))))))))))))))))))))))))))); }",
        "div { transform: scale(); }",
        "div { transform: translate(); }",
        "div { transform: 中文(1px); }",
        "div { background-image: 中文渐变(red, blue); }",
        "div { width: 中文(10px); }",
        "div { transition: bogus-prop 100ms; }",
        "div { animation: pulse 200ms unknown_extra; }",
        "div { grid-column: foo / bar; }",
        "div { grid-row: 1 / nope; }",
        "div { width: var(--unclosed; }",
        "div { width: var(not_custom); }",
        "div { width: var(); }",
        "div { box-shadow: inset 0 2px 4px #000; }",
        "div { text-shadow: 0 2px 4px #000; }",
        "div { background-image: linear-gradient(45deg, #ff0000, #ffff00, #0000ff); }",
        "div { background-image: linear-gradient(45deg, #ff0000 20%, #0000ff 80%); }",
    ];
    for css in invalid_cases {
        assert!(
            parse_stylesheet(css, "bad.css").is_err(),
            "expected Err for: {css}"
        );
    }

    // Axis-aligned multi-stop & non-zero-start linear-gradient and 0-blur text-shadow are accepted.
    assert!(
        parse_stylesheet(
            "div { background-image: linear-gradient(180deg, #ff0000 20%, #ffff00 50%, #0000ff 80%); text-shadow: 1px 2px 0px #000; }",
            "ok.css"
        )
        .is_ok()
    );
}

fn plain_el<'a>(tag: &'a str, is_root: bool, parent: Option<MockEl<'a>>) -> MockEl<'a> {
    MockEl {
        tag,
        id: None,
        classes: vec![],
        part: None,
        is_root,
        is_host: false,
        pseudos: vec![],
        parent: parent.map(Box::new),
    }
}

#[test]
fn two_phase_custom_vars_border_style_none_and_inherited_trace_work() {
    let css = r#"
        :root {
            --a: var(--b);
            --b: 180px;
            --cyc1: var(--cyc2, 12px);
            --cyc2: var(--cyc1, 24px);
            color: #112233;
        }
        div {
            width: var(--a);
            padding-top: var(--cyc1);
            border: 4px solid #ff0000;
            border-style: none solid none solid;
        }
    "#;
    let sheet = parse_stylesheet(css, "vars.css").expect("valid css");
    let ctx = StyleContext::default();
    let resolver = StyleResolver::default();
    let root_el = plain_el("section", true, None);
    let (root_style, root_trace) = resolver.resolve(&root_el, &[&sheet], &[], None, &ctx, true);
    assert_eq!(
        root_style.custom_vars.get("--a").map(String::as_str),
        Some("180px")
    );
    assert_eq!(
        root_style.custom_vars.get("--cyc1").map(String::as_str),
        Some("24px")
    );

    let child_el = plain_el("div", false, Some(root_el));
    let (child_style, child_trace) = resolver.resolve_with_parent_trace(
        &child_el,
        &[&sheet],
        &[],
        Some((&root_style, root_trace.as_ref())),
        &ctx,
        true,
    );
    assert_eq!(
        ctx.resolve_dimension_px(&child_style.width, 0.0),
        Some(180.0)
    );
    assert_eq!(
        ctx.resolve_dimension_px(&child_style.padding[0], 0.0),
        Some(24.0)
    );
    assert_eq!(child_style.border.top_width, 0.0);
    assert_eq!(child_style.border.right_width, 4.0);
    assert_eq!(child_style.border.bottom_width, 0.0);
    assert_eq!(child_style.border.left_width, 4.0);

    let trace = child_trace.unwrap();
    // `width` final_value must show resolved `180px`, NOT unexpanded `var(--a)`.
    assert_eq!(trace.properties["width"].final_value, "180px");
    // Inherited `color` preserves ancestor winning rule.
    let color_trace = &trace.properties["color"];
    assert!(color_trace.inherited);
    assert_eq!(color_trace.final_value, "#112233");
    assert_eq!(color_trace.winner.as_ref().unwrap().selector, ":root");
}

#[test]
fn transform_affine_preserves_order_percent_translate_and_pixel_origin() {
    let css = r#"
        div {
            transform-origin: 20px 10px;
            transform: rotate(90deg) translateX(50%);
        }
    "#;
    let sheet = parse_stylesheet(css, "tf.css").unwrap();
    let ctx = StyleContext::default();
    let resolver = StyleResolver::default();
    let el = plain_el("div", false, None);
    let (style, _) = resolver.resolve(&el, &[&sheet], &[], None, &ctx, false);
    // Element box (100, 50, w=200, h=40): origin is at (120, 60).
    // 50% of width = 100px. Rotate 90deg THEN translateX(100px) moves origin (120,60) -> (120, 160)!
    let affine = style.resolve_transform_affine(100.0, 50.0, 200.0, 40.0, &ctx);
    let (px, py) = affine.transform_point(120.0, 60.0);
    assert!((px - 120.0).abs() < 1e-2, "px={px}");
    assert!((py - 160.0).abs() < 1e-2, "py={py}");
    let inv = affine.try_inverse().unwrap();
    let (bx, by) = inv.transform_point(px, py);
    assert!((bx - 120.0).abs() < 1e-2);
    assert!((by - 60.0).abs() < 1e-2);

    // StyleTrace must report exact transform operation list rather than pre-layout translate(0px, ...).
    let (_, trace) = resolver.resolve(&el, &[&sheet], &[], None, &ctx, true);
    let tf_trace = &trace.unwrap().properties["transform"].final_value;
    assert_eq!(tf_trace, "rotate(90deg) translateX(50%)");
}

#[test]
fn non_finite_floats_deep_var_nesting_and_huge_grid_repeat_return_err_without_panic() {
    let mut deep_var = String::from("12px");
    for i in 0..40 {
        deep_var = format!("var(--v{i}, {deep_var})");
    }
    let deep_var_css = format!("div {{ width: {deep_var}; }}");

    let mut deep_minmax = String::from("1fr");
    for _ in 0..20 {
        deep_minmax = format!("minmax(10px, {deep_minmax})");
    }
    let deep_minmax_css = format!("div {{ grid-template-columns: {deep_minmax}; }}");

    let bad_cases = [
        "div { font-size: clamp(NaN, 12px, 20px); }",
        "div { width: calc(inf + 10px); }",
        "div { width: -infpx; }",
        "div { opacity: NaN; }",
        "div { transition: opacity NaNms linear; }",
        "div { color: rgb(NaN, 0, 0); }",
        "div { grid-template-columns: repeat(100000, 1fr); }",
        "div { grid-template-columns: repeat(0, 1fr); }",
        &deep_var_css,
        &deep_minmax_css,
    ];
    for css in bad_cases {
        assert!(
            parse_stylesheet(css, "fuzz.css").is_err(),
            "expected Err for: {css}"
        );
    }

    // Defensive eval_calc never panics and always yields finite values even on synthetic NaN/inf inputs.
    let ctx = StyleContext::default();
    let nan_clamp = crate::CalcExpr::Clamp(
        Box::new(crate::CalcExpr::Number(f32::NAN)),
        Box::new(crate::CalcExpr::Number(12.0)),
        Box::new(crate::CalcExpr::Number(20.0)),
    );
    let res = ctx.eval_calc(&nan_clamp, 100.0);
    assert!(res.is_finite() && (res - 12.0).abs() < 1e-4, "res={res}");
    assert_eq!(ctx.eval_calc(&nan_clamp, f32::NAN), 12.0);
    let pct_clamp = crate::CalcExpr::Clamp(
        Box::new(crate::CalcExpr::Length(crate::Length::percent(10.0))),
        Box::new(crate::CalcExpr::Length(crate::Length::percent(50.0))),
        Box::new(crate::CalcExpr::Length(crate::Length::percent(90.0))),
    );
    assert_eq!(ctx.eval_calc(&pct_clamp, f32::NAN), 0.0);
}

fn resolve_chain_root(v0_decl: &str, fanout: usize, sep: &str, tail_rule: &str) -> ComputedStyle {
    let mut css = format!(":root {{ --v0: {v0_decl};");
    for i in 1..=16 {
        let rhs = std::iter::repeat_n(format!("var(--v{})", i - 1), fanout)
            .collect::<Vec<_>>()
            .join(sep);
        css.push_str(&format!(" --v{i}: {rhs};"));
    }
    css.push_str(" }\n");
    css.push_str(tail_rule);
    let sheet = parse_stylesheet(&css, "chain.css").expect("syntax valid");
    StyleResolver::default()
        .resolve(
            &plain_el("section", true, None),
            &[&sheet],
            &[],
            None,
            &StyleContext::default(),
            false,
        )
        .0
}

mod limits;
