//! `#[derive(UiTemplate)]` compiler: validates external `.html`/`.css` and emits `RetainedComponent`.

use crate::html::{HtmlElement, HtmlError, HtmlLoc, HtmlNode, parse_html};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use std::collections::HashSet;
use std::path::Path;
use syn::{DeriveInput, Fields, Ident, LitStr, Path as SynPath};

pub struct UiAttrs {
    pub html: String,
    pub css: String,
    pub action: SynPath,
    pub dom: SynPath,
}

pub fn parse_ui_attrs(input: &DeriveInput) -> Result<UiAttrs, syn::Error> {
    let mut html = None;
    let mut css = None;
    let mut action = None;
    let mut dom: SynPath = crate::default_dom_path();

    for attr in &input.attrs {
        if !attr.path().is_ident("ui") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("html") {
                let lit: LitStr = meta.value()?.parse()?;
                html = Some(lit.value());
                Ok(())
            } else if meta.path.is_ident("css") {
                let lit: LitStr = meta.value()?.parse()?;
                css = Some(lit.value());
                Ok(())
            } else if meta.path.is_ident("action") {
                let p: SynPath = meta.value()?.parse()?;
                action = Some(p);
                Ok(())
            } else if meta.path.is_ident("dom") {
                let lit: LitStr = meta.value()?.parse()?;
                dom = syn::parse_str(&lit.value())?;
                Ok(())
            } else {
                Err(meta.error("expected html, css, action, or dom inside #[ui(...)]"))
            }
        })?;
    }

    let span = input.ident.span();
    let html = html.ok_or_else(|| syn::Error::new(span, "missing #[ui(html = \"...\")]"))?;
    let css = css.ok_or_else(|| syn::Error::new(span, "missing #[ui(css = \"...\")]"))?;
    let action = action.ok_or_else(|| syn::Error::new(span, "missing #[ui(action = ...)]"))?;
    Ok(UiAttrs {
        html,
        css,
        action,
        dom,
    })
}

pub fn expand_ui_template(input: DeriveInput) -> Result<TokenStream, syn::Error> {
    let attrs = parse_ui_attrs(&input)?;
    let struct_name = &input.ident;
    let vis = &input.vis;
    let fields = extract_struct_fields(&input)?;

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into());
    let html_full = Path::new(&manifest_dir).join(&attrs.html);
    let css_full = Path::new(&manifest_dir).join(&attrs.css);

    let html_src = std::fs::read_to_string(&html_full).map_err(|e| {
        syn::Error::new(
            struct_name.span(),
            format!("{}:1:1: cannot read HTML template: {e}", attrs.html),
        )
    })?;
    let css_src = std::fs::read_to_string(&css_full).map_err(|e| {
        syn::Error::new(
            struct_name.span(),
            format!("{}:1:1: cannot read CSS stylesheet: {e}", attrs.css),
        )
    })?;

    compile_template_sources(struct_name, vis, &fields, &attrs, &html_src, &css_src)
        .map_err(|msg| syn::Error::new(struct_name.span(), msg))
}

fn extract_struct_fields(input: &DeriveInput) -> Result<HashSet<String>, syn::Error> {
    let syn::Data::Struct(data) = &input.data else {
        return Err(syn::Error::new(
            input.ident.span(),
            "#[derive(UiTemplate)] only supports structs with named fields",
        ));
    };
    let Fields::Named(named) = &data.fields else {
        return Err(syn::Error::new(
            input.ident.span(),
            "#[derive(UiTemplate)] requires named struct fields",
        ));
    };
    Ok(named
        .named
        .iter()
        .filter_map(|f| f.ident.as_ref().map(ToString::to_string))
        .collect())
}

/// Pure, filesystem-independent template compiler (directly unit-testable!).
pub fn compile_template_sources(
    struct_name: &Ident,
    vis: &syn::Visibility,
    fields: &HashSet<String>,
    attrs: &UiAttrs,
    html_src: &str,
    css_src: &str,
) -> Result<TokenStream, String> {
    // 1. Validate CSS with exact `<file>:<line>:<col>` diagnostics.
    pipit_css::parse_stylesheet(css_src, &attrs.css).map_err(|e| e.to_string())?;

    // 2. Parse HTML with exact `<file>:<line>:<col>` diagnostics.
    let nodes = parse_html(html_src, &attrs.html).map_err(|e| e.to_string())?;
    let elements: Vec<&HtmlElement> = nodes
        .iter()
        .filter_map(|n| match n {
            HtmlNode::Element(el) => Some(el),
            HtmlNode::Text(_) => None,
        })
        .collect();
    if elements.len() != 1 {
        return Err(format!(
            "{}:1:1: HTML template must have exactly one root element, found {}",
            attrs.html,
            elements.len()
        ));
    }
    let root_el = elements[0];
    if root_el
        .attrs
        .iter()
        .any(|a| matches!(a.name.as_str(), "p-if" | "p-for"))
    {
        return Err(HtmlError::new(
            &root_el.loc.file,
            root_el.loc.line,
            root_el.loc.col,
            "root template element cannot have p-if or p-for; wrap it in a container element",
        )
        .to_string());
    }

    let mut shared_counter = 0usize;
    let mut helper_structs = Vec::new();
    let shared = CodegenShared {
        dom: &attrs.dom,
        action: &attrs.action,
        fields,
        struct_name,
        vis,
    };
    let mut cg = Codegen::new(
        shared,
        &mut shared_counter,
        &mut helper_structs,
        quote! { state },
    );

    let scope = Scope::Root;
    let root_var = cg.emit_element(root_el, quote! { parent }, None, &scope, true)?;
    cg.mount_stmts
        .push(quote! { doc.set_host(#root_var, true); });
    let slot_expr = if let Some(slot_ident) = &cg.slot_field {
        quote! { state.#slot_ident }
    } else {
        quote! { state.#root_var }
    };

    let state_name = format_ident!("{}State", struct_name);
    let sheet_const_name = format_ident!(
        "__PIPIT_UI_SHEET_{}",
        struct_name.to_string().to_uppercase()
    );
    let dom = &attrs.dom;
    let action = &attrs.action;
    let html_rel = &attrs.html;
    let css_rel = &attrs.css;
    let state_fields = cg.state_fields;
    let state_field_names = cg.state_field_names;
    let mount_stmts = cg.mount_stmts;
    let patch_stmts = cg.patch_stmts;

    Ok(quote! {
        // Stable-Rust external file dependency tracking for Cargo & Forge.
        const _: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #html_rel));
        const _: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #css_rel));

        static #sheet_const_name: #dom::Sheet = #dom::Sheet::from_static(
            concat!(env!("CARGO_PKG_NAME"), "@", env!("CARGO_PKG_VERSION"), "/", #css_rel),
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #css_rel)),
            if cfg!(debug_assertions) {
                Some(concat!(env!("CARGO_MANIFEST_DIR"), "/", #css_rel))
            } else {
                None
            },
        );

        #(#helper_structs)*

        #vis struct #state_name {
            #(#state_fields,)*
        }

        impl #dom::RetainedComponent for #struct_name {
            type Props<'a> = &'a Self;
            type State = #state_name;
            type Action = #action;

            const SHEET: &'static #dom::Sheet = &#sheet_const_name;

            fn mount(
                doc: &mut #dom::Document,
                parent: #dom::NodeId,
                props: Self::Props<'_>,
            ) -> Self::State {
                doc.attach_static_sheet(Self::SHEET);
                #(#mount_stmts)*
                let mut state = #state_name {
                    #(#state_field_names,)*
                };
                Self::patch(doc, &mut state, props);
                state
            }

            fn slot(state: &Self::State) -> #dom::NodeId {
                #slot_expr
            }

            fn patch(
                doc: &mut #dom::Document,
                state: &mut Self::State,
                props: Self::Props<'_>,
            ) {
                #(#patch_stmts)*
            }
        }
    })
}

pub(crate) enum Scope<'a> {
    Root,
    Local { var: &'a str, parent: &'a Scope<'a> },
}

#[derive(Clone, Copy)]
pub(crate) struct CodegenShared<'a> {
    pub(crate) dom: &'a SynPath,
    pub(crate) action: &'a SynPath,
    pub(crate) fields: &'a HashSet<String>,
    pub(crate) struct_name: &'a Ident,
    pub(crate) vis: &'a syn::Visibility,
}

pub(crate) struct Codegen<'a> {
    pub(crate) shared: CodegenShared<'a>,
    pub(crate) dom: &'a SynPath,
    pub(crate) action: &'a SynPath,
    pub(crate) fields: &'a HashSet<String>,
    pub(crate) struct_name: &'a Ident,
    pub(crate) vis: &'a syn::Visibility,
    pub(crate) counter: &'a mut usize,
    pub(crate) helper_structs: &'a mut Vec<TokenStream>,
    pub(crate) state_prefix: TokenStream,
    pub(crate) state_fields: Vec<TokenStream>,
    pub(crate) state_field_names: Vec<Ident>,
    pub(crate) mount_stmts: Vec<TokenStream>,
    pub(crate) patch_stmts: Vec<TokenStream>,
    pub(crate) slot_field: Option<Ident>,
    pub(crate) in_control_flow: bool,
}

impl<'a> Codegen<'a> {
    pub(crate) fn new(
        shared: CodegenShared<'a>,
        counter: &'a mut usize,
        helper_structs: &'a mut Vec<TokenStream>,
        state_prefix: TokenStream,
    ) -> Self {
        Self {
            shared,
            dom: shared.dom,
            action: shared.action,
            fields: shared.fields,
            struct_name: shared.struct_name,
            vis: shared.vis,
            counter,
            helper_structs,
            state_prefix,
            state_fields: Vec::new(),
            state_field_names: Vec::new(),
            mount_stmts: Vec::new(),
            patch_stmts: Vec::new(),
            slot_field: None,
            in_control_flow: false,
        }
    }

    pub(crate) fn next_ident(&mut self, prefix: &str) -> Ident {
        *self.counter += 1;
        format_ident!("{prefix}_{}", *self.counter)
    }

    pub(crate) fn state_access(&self, field: &Ident) -> TokenStream {
        let prefix = &self.state_prefix;
        quote! { #prefix.#field }
    }

    pub(crate) fn resolve_path(
        &self,
        raw: &str,
        scope: &Scope<'_>,
        loc: &HtmlLoc,
    ) -> Result<TokenStream, String> {
        let trimmed = raw.trim();
        let (neg, path) = match trimmed.strip_prefix('!') {
            Some(rest) => (true, rest.trim()),
            None => (false, trimmed),
        };
        let parts: Vec<&str> = path.split('.').collect();
        let first = parts[0];
        let base = if scope_has(scope, first) {
            let id = format_ident!("{first}");
            quote! { #id }
        } else if self.fields.contains(first) {
            let id = format_ident!("{first}");
            quote! { props.#id }
        } else {
            return Err(HtmlError::new(
                &loc.file,
                loc.line,
                loc.col,
                format!("unknown template field '{first}'"),
            )
            .to_string());
        };
        let mut expr = base;
        for seg in &parts[1..] {
            let id = format_ident!("{seg}");
            expr = quote! { #expr.#id };
        }
        if neg {
            Ok(quote! { !(#expr) })
        } else {
            Ok(expr)
        }
    }

    pub(crate) fn emit_element(
        &mut self,
        el: &HtmlElement,
        parent_expr: TokenStream,
        before_anchor: Option<TokenStream>,
        scope: &Scope<'_>,
        check_directives: bool,
    ) -> Result<Ident, String> {
        if check_directives {
            if let Some(for_attr) = el.attrs.iter().find(|a| a.name == "p-for") {
                return self.emit_for_element(el, for_attr, parent_expr, scope);
            }
            if let Some(if_attr) = el.attrs.iter().find(|a| a.name == "p-if") {
                return self.emit_if_element(el, if_attr, parent_expr, scope);
            }
        }

        let dom = self.dom;
        let node_field = self.next_ident("node");
        let tag = &el.tag;

        self.state_fields
            .push(quote! { pub #node_field: #dom::NodeId });
        self.state_field_names.push(node_field.clone());
        if let Some(anchor) = before_anchor {
            self.mount_stmts.push(quote! {
                let #node_field = doc.create_element_before(#parent_expr, Some(#anchor), #tag);
            });
        } else {
            self.mount_stmts
                .push(quote! { let #node_field = doc.create_element(#parent_expr, #tag); });
        }
        if el.tag == "slot" {
            if self.in_control_flow {
                return Err(HtmlError::new(
                    &el.loc.file,
                    el.loc.line,
                    el.loc.col,
                    "<slot/> cannot appear inside p-if or p-for; place <slot/> inside an unconditional container and toggle visibility with CSS/class",
                )
                .to_string());
            }
            if self.slot_field.is_none() {
                self.slot_field = Some(node_field.clone());
            }
        }

        let node_ref = self.state_access(&node_field);
        for attr in &el.attrs {
            let mut m = Vec::new();
            let mut p = Vec::new();
            self.emit_attr_expr(&node_field, &node_ref, attr, scope, &mut m, &mut p)?;
            self.mount_stmts.extend(m);
            self.patch_stmts.extend(p);
        }

        // Single pure text child uses `doc.set_text(node, ...)` (zero extra nodes);
        // mixed children create dedicated text nodes in exact DOM order.
        let single_text_only =
            el.children.len() == 1 && matches!(el.children[0], HtmlNode::Text(_));
        for child in &el.children {
            match child {
                HtmlNode::Text(parts) => {
                    let text_expr = self.emit_text_expr(parts, scope)?;
                    if single_text_only {
                        let target = self.state_access(&node_field);
                        self.patch_stmts
                            .push(quote! { doc.set_text(#target, &(#text_expr)); });
                    } else {
                        let txt_field = self.next_ident("text");
                        self.state_fields
                            .push(quote! { pub #txt_field: #dom::NodeId });
                        self.state_field_names.push(txt_field.clone());
                        self.mount_stmts
                            .push(quote! { let #txt_field = doc.create_text(#node_field, ""); });
                        let target = self.state_access(&txt_field);
                        self.patch_stmts
                            .push(quote! { doc.set_text(#target, &(#text_expr)); });
                    }
                }
                HtmlNode::Element(child_el) => {
                    let _ =
                        self.emit_element(child_el, quote! { #node_field }, None, scope, true)?;
                }
            }
        }
        Ok(node_field)
    }
}

fn scope_has(scope: &Scope<'_>, name: &str) -> bool {
    match scope {
        Scope::Root => false,
        Scope::Local { var, parent } => *var == name || scope_has(parent, name),
    }
}
