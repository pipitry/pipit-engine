//! Procedural macros for Pipit UI v2:
//! - `#[derive(UiTemplate)]` with external `.html` + `.css` files (100% stable Rust via `include_str!`)
//! - `sheet!("rel/path.css")` and `css! { ... }` with compile-time `pipit-css` validation
//! - `ui!(retain ...)` and `ui!(patch ...)` inline Rust DSL escape hatch

mod html;
mod html_validate;
mod inline_ui;
mod template;
mod template_attrs;
mod template_control;

use proc_macro::TokenStream;
use quote::quote;
use std::path::Path;
use syn::{
    DeriveInput, Ident, LitStr, Path as SynPath, Token,
    parse::{Parse, ParseStream},
    parse_macro_input,
};

fn default_dom_path() -> syn::Path {
    syn::parse_quote!(::pipit_ui::dom)
}

struct SheetArgs {
    path: LitStr,
    dom: SynPath,
}

impl Parse for SheetArgs {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let path: LitStr = input.parse()?;
        let mut dom: SynPath = default_dom_path();
        if input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
            if !input.is_empty() {
                let key: Ident = input.parse()?;
                if key != "dom" {
                    return Err(syn::Error::new(key.span(), "expected `dom = <path>`"));
                }
                input.parse::<Token![=]>()?;
                dom = input.parse()?;
            }
        }
        Ok(Self { path, dom })
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Derive `pipit_ui::dom::RetainedComponent` from an external `.html` + `.css` pair.
#[proc_macro_derive(UiTemplate, attributes(ui))]
pub fn derive_ui_template(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match template::expand_ui_template(input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Compile-time validated external CSS stylesheet returning `&'static pipit_ui::dom::Sheet`.
///
/// Tracks the external file on stable Rust via `include_str!` and attaches its
/// disk path in debug builds for dev hot-reload.
#[proc_macro]
pub fn sheet(input: TokenStream) -> TokenStream {
    expand_sheet(parse_macro_input!(input as SheetArgs)).into()
}

fn expand_sheet(args: SheetArgs) -> proc_macro2::TokenStream {
    let SheetArgs {
        path: path_lit,
        dom,
    } = args;
    let rel_path = path_lit.value();
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into());
    let full_path = Path::new(&manifest_dir).join(&rel_path);
    let css_src = match std::fs::read_to_string(&full_path) {
        Ok(src) => src,
        Err(err) => {
            let msg = format!("{rel_path}:1:1: cannot read CSS stylesheet: {err}");
            return syn::Error::new(path_lit.span(), msg).to_compile_error();
        }
    };
    if let Err(err) = pipit_css::parse_stylesheet(&css_src, &rel_path) {
        return syn::Error::new(path_lit.span(), err.to_string()).to_compile_error();
    }
    quote! {{
        const _: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #rel_path));
        static __PIPIT_SHEET: #dom::Sheet = #dom::Sheet::from_static(
            concat!(env!("CARGO_PKG_NAME"), "@", env!("CARGO_PKG_VERSION"), "/", #rel_path),
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #rel_path)),
            if cfg!(debug_assertions) {
                Some(concat!(env!("CARGO_MANIFEST_DIR"), "/", #rel_path))
            } else {
                None
            },
        );
        &__PIPIT_SHEET
    }}
}

/// Compile-time validated inline CSS string returning `&'static pipit_ui::dom::Sheet`.
/// Supports optional `, dom = path::to::dom` after a string literal.
#[proc_macro]
pub fn css(input: TokenStream) -> TokenStream {
    expand_css(input.into()).into()
}

fn expand_css(input: proc_macro2::TokenStream) -> proc_macro2::TokenStream {
    let (css_src, dom) = if let Ok(args) = syn::parse2::<SheetArgs>(input.clone()) {
        (args.path.value(), args.dom)
    } else {
        (input.to_string(), default_dom_path())
    };
    let source_name = format!("<inline-css:{:016x}>", fnv1a_64(css_src.as_bytes()));
    if let Err(err) = pipit_css::parse_stylesheet(&css_src, &source_name) {
        return syn::Error::new(proc_macro2::Span::call_site(), err.to_string()).to_compile_error();
    }
    quote! {{
        static __PIPIT_INLINE_SHEET: #dom::Sheet =
            #dom::Sheet::from_static(#source_name, #css_src, None);
        &__PIPIT_INLINE_SHEET
    }}
}

/// Escape-hatch inline Rust UI macro (`ui!(retain ...)` / `ui!(patch ...)`).
#[proc_macro]
pub fn ui(input: TokenStream) -> TokenStream {
    let parsed = parse_macro_input!(input as inline_ui::UiMacroInput);
    inline_ui::expand_ui_macro(parsed).into()
}

#[cfg(test)]
mod tests {
    use super::{
        default_dom_path,
        template::{UiAttrs, compile_template_sources},
    };
    use quote::format_ident;
    use std::collections::HashSet;

    #[test]
    fn explicit_dom_replaces_the_default_in_all_three_expansions() {
        let template = super::template::expand_ui_template(syn::parse_quote! {
            #[ui(html = "tests/fixtures/view.html", css = "tests/fixtures/view.css",
                 action = Action, dom = "alias::dom")]
            struct View { label: String }
        })
        .unwrap();
        let sheet = super::expand_sheet(syn::parse_quote!(
            "tests/fixtures/view.css",
            dom = alias::dom
        ));
        let inline = super::expand_css(quote::quote!("span { opacity: 0.5; }", dom = alias::dom));
        assert!(
            template
                .to_string()
                .contains("impl alias :: dom :: RetainedComponent")
        );
        for (name, tokens) in [("UiTemplate", template), ("sheet", sheet), ("css", inline)] {
            let output = tokens.to_string();
            assert!(
                output.contains("alias :: dom :: Sheet :: from_static"),
                "{name}: {output}"
            );
            assert!(!output.contains("pipit_ui"), "{name}: {output}");
        }
    }

    fn attrs() -> UiAttrs {
        UiAttrs {
            html: "src/ui/home.html".into(),
            css: "src/ui/home.css".into(),
            action: syn::parse_quote!(MenuAction),
            dom: default_dom_path(),
        }
    }

    fn compile_template(
        name: &str,
        fields: &[&str],
        html: &str,
        css: &str,
    ) -> Result<String, String> {
        let set: HashSet<String> = fields.iter().map(|s| (*s).to_owned()).collect();
        compile_template_sources(
            &format_ident!("{name}"),
            &syn::parse_quote!(pub),
            &set,
            &attrs(),
            html,
            css,
        )
        .map(|ts| ts.to_string())
    }

    #[test]
    fn valid_template_compiles_with_all_four_binding_primitives() {
        let html = r#"
            <section class="menu">
                <h1>{{ title }}</h1>
                <div p-if="notice as msg" class="banner">{{ msg }}</div>
                <div class="list">
                    <button p-for="item in items" p-key="item.id" :class:primary="item.primary" on:click="MenuAction::Open(item.id.clone())">
                        <span>{{ item.label }}</span>
                    </button>
                </div>
                <canvas slot-id="hero-stage"/>
                <slot/>
            </section>
        "#;
        let css = r#"
            .menu { display: flex; flex-direction: column; width: 100%; height: 100%; }
            button.primary { background-color: #ffd665; }
        "#;
        let rendered = compile_template("HomeView", &["title", "notice", "items"], html, css)
            .expect("template should compile");
        assert!(rendered.contains("impl :: pipit_ui :: dom :: RetainedComponent for HomeView"));
        assert!(rendered.contains("include_str !"));
        assert!(rendered.contains("KeyedList"));
        assert!(rendered.contains("set_host"));
    }

    #[test]
    fn rejects_unknown_dynamic_attr_and_arbitrary_action_rust_expressions() {
        let bad_cases = [
            ("<section><div :foo=\"flag\">x</div></section>", ":foo"),
            (
                "<section><button on:click=\"std::process::exit(1)\">x</button></section>",
                "on:click",
            ),
            (
                "<section><button on:click=\"MenuAction::Open(flag.dangerous())\">x</button></section>",
                "dangerous",
            ),
            (
                "<section><button on:click=\"MenuAction::Wrap(EvilFunc(flag))\">x</button></section>",
                "Option::Some",
            ),
        ];
        for (html, needle) in bad_cases {
            let err = compile_template(
                "BadView",
                &["flag", "items"],
                html,
                "section { display: flex; }",
            )
            .unwrap_err();
            assert!(
                err.contains("src/ui/home.html:") && err.contains(needle),
                "unexpected err: {err}"
            );
        }

        // Option::Some(...) and None remain allowed and are canonicalized to ::core::option::Option::*.
        let ok_option = compile_template(
            "OptView",
            &["flag"],
            r#"<section>
                <button on:click="MenuAction::Pick(Some(flag))">a</button>
                <button on:click="MenuAction::Pick(Option::Some(flag))">b</button>
                <button on:click="MenuAction::Pick(None)">c</button>
                <button on:click="MenuAction::Pick(Option::None)">d</button>
            </section>"#,
            "section { display: flex; }",
        )
        .expect("Option payload should compile");
        assert_eq!(
            ok_option
                .matches(":: core :: option :: Option :: Some")
                .count(),
            2,
            "Some and Option::Some must be canonicalized: {ok_option}"
        );
        assert_eq!(
            ok_option
                .matches(":: core :: option :: Option :: None")
                .count(),
            2,
            "None and Option::None must be canonicalized: {ok_option}"
        );
    }

    #[test]
    fn html_entities_mixed_text_and_p_if_inside_p_for_compile_cleanly() {
        let html = r#"
            <section>
                <div class="mixed">Hello &amp; <span>&lt;world&gt;</span> &quot;ok&quot;</div>
                <div p-for="item in items" p-key="item.id" p-if="item.enabled">
                    <span p-if="item.badge as b" :class:hot="b.hot" on:click="MenuAction::Open(b.id.clone())">{{ b.label }}</span>
                </div>
            </section>
        "#;
        let rendered = compile_template("RichView", &["items"], html, ":host { display: flex; }")
            .expect("rich template should compile");
        assert!(rendered.contains("create_text"));
        assert!(rendered.contains("Hello &"));
        assert!(rendered.contains("<world>"));
        assert!(rendered.contains("reconcile_before"));
    }

    #[test]
    fn bad_html_field_tag_script_and_css_report_exact_file_line_col() {
        let fields: HashSet<String> = ["title".into()].into_iter().collect();
        let cases = [
            (
                "BadField",
                "<section>\n  <h1>{{ missing_field }}</h1>\n</section>",
                "section { display: flex; }",
                "src/ui/home.html:2:7:",
                Some("missing_field"),
            ),
            (
                "BadTag",
                "<section>\n  <script>alert(1)</script>\n</section>",
                "section { display: flex; }",
                "src/ui/home.html:2:3:",
                None,
            ),
            (
                "BadCss",
                "<section><h1>{{ title }}</h1></section>",
                "section {\n  float: left;\n}",
                "src/ui/home.css:2:3:",
                Some("float"),
            ),
            (
                "BadEvent",
                "<section>\n  <button onclick=\"boom()\">x</button>\n</section>",
                "section { display: flex; }",
                "src/ui/home.html:2:11:",
                None,
            ),
        ];
        for (name, html, css, expected_prefix, needle) in cases {
            let err = compile_template_sources(
                &format_ident!("{name}"),
                &syn::parse_quote!(pub),
                &fields,
                &attrs(),
                html,
                css,
            )
            .unwrap_err();
            assert!(
                err.starts_with(expected_prefix),
                "{name}: unexpected diagnostic: {err}"
            );
            if let Some(text) = needle {
                assert!(err.contains(text), "{name}: err={err}");
            }
        }
    }

    #[test]
    fn canvas_slot_id_is_statically_validated() {
        let fields: HashSet<String> = HashSet::new();
        let ok = compile_template_sources(
            &format_ident!("CanvasOk"),
            &syn::parse_quote!(pub),
            &fields,
            &attrs(),
            r#"<section><canvas slot-id="loading-effect"/><canvas slot-id="almanac_preview:main"/></section>"#,
            "section { display: flex; }",
        )
        .expect("valid canvas slots should compile")
        .to_string();
        assert!(ok.contains("loading-effect"));
        assert!(ok.contains("almanac_preview:main"));

        let bad_cases = [
            ("<section><canvas/></section>", "slot-id"),
            (
                "<section><canvas slot-id=\"\"/></section>",
                "invalid slot-id",
            ),
            (
                "<section><canvas slot-id=\"bad slot!\"/></section>",
                "invalid slot-id",
            ),
            (
                "<section><canvas slot-id=\"-leading-dash\"/></section>",
                "invalid slot-id",
            ),
        ];
        for (html, needle) in bad_cases {
            let err = compile_template_sources(
                &format_ident!("CanvasBad"),
                &syn::parse_quote!(pub),
                &fields,
                &attrs(),
                html,
                "section { display: flex; }",
            )
            .unwrap_err();
            assert!(err.contains(needle), "html={html}, err={err}");
        }
    }

    #[test]
    fn slot_inside_control_flow_is_rejected_with_exact_location() {
        let fields: HashSet<String> = ["show".into(), "items".into()].into_iter().collect();
        let cases = [
            (
                "SlotInIf",
                "<section>\n  <div p-if=\"show\">\n    <slot/>\n  </div>\n</section>",
                "src/ui/home.html:3:5:",
            ),
            (
                "SlotInFor",
                "<section>\n  <div p-for=\"item in items\" p-key=\"item.id\">\n    <slot/>\n  </div>\n</section>",
                "src/ui/home.html:3:5:",
            ),
            (
                "SlotWithDirectIf",
                "<section>\n  <slot p-if=\"show\"/>\n</section>",
                "src/ui/home.html:2:3:",
            ),
        ];
        for (name, html, expected_loc) in cases {
            let err = compile_template_sources(
                &format_ident!("{name}"),
                &syn::parse_quote!(pub),
                &fields,
                &attrs(),
                html,
                "section { display: flex; }",
            )
            .unwrap_err();
            assert!(
                err.starts_with(expected_loc),
                "{name}: expected {expected_loc}, got {err}"
            );
            assert!(
                err.contains("unconditional container"),
                "{name}: expected guidance, got {err}"
            );
        }

        // Unconditional <slot/> inside a class-toggled container compiles and binds slot() to the slot node.
        let ok = compile_template_sources(
            &format_ident!("SlotOk"),
            &syn::parse_quote!(pub),
            &fields,
            &attrs(),
            "<section><div :class:is-hidden=\"!show\"><slot/></div></section>",
            "section { display: flex; }",
        )
        .expect("unconditional slot must compile")
        .to_string();
        assert!(
            ok.contains("state . node_3"),
            "slot() must bind to <slot/>: {ok}"
        );
    }
}
