//! Escape-hatch `ui!(retain ...)` and `ui!(patch ...)` inline Rust macros preserving `Span`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{
    Block, Expr, Ident, LitStr, Pat, Token, braced, parenthesized,
    parse::{Parse, ParseStream},
};

pub enum UiMacroInput {
    Retain {
        doc: Box<Expr>,
        parent: Box<Expr>,
        nodes: Vec<UiStmt>,
    },
    Patch {
        doc: Box<Expr>,
        patches: Vec<PatchItem>,
    },
}

pub enum UiStmt {
    Element(UiElementStmt),
    If {
        cond: Box<Expr>,
        then_body: Vec<UiStmt>,
        else_body: Option<Vec<UiStmt>>,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<(Pat, Vec<UiStmt>)>,
    },
    For {
        pat: Box<Pat>,
        iter: Box<Expr>,
        body: Vec<UiStmt>,
    },
    Text(Box<Expr>),
}

pub struct UiElementStmt {
    pub tag: Ident,
    pub props: Vec<UiProp>,
    pub children: Vec<UiStmt>,
}

pub enum UiProp {
    StaticClass(Ident),
    StaticId(Ident),
    Ref(Expr),
    DynClass(Ident, Expr),
    DynStyle(String, Expr),
    OnClick(Expr),
    Text(Expr),
}

pub struct PatchItem {
    pub node: Expr,
    pub props: Vec<UiProp>,
}

impl Parse for UiMacroInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mode: Ident = input.parse()?;
        if mode == "retain" {
            let doc: Expr = input.parse()?;
            input.parse::<Token![,]>()?;
            let parent: Expr = input.parse()?;
            input.parse::<Token![=>]>()?;
            let content;
            braced!(content in input);
            let nodes = parse_stmts(&content)?;
            Ok(Self::Retain {
                doc: Box::new(doc),
                parent: Box::new(parent),
                nodes,
            })
        } else if mode == "patch" {
            let doc: Expr = input.parse()?;
            input.parse::<Token![=>]>()?;
            let content;
            braced!(content in input);
            let mut patches = Vec::new();
            while !content.is_empty() {
                let node = Expr::parse_without_eager_brace(&content)?;
                let inner;
                braced!(inner in content);
                let props = parse_props(&inner)?;
                patches.push(PatchItem { node, props });
            }
            Ok(Self::Patch {
                doc: Box::new(doc),
                patches,
            })
        } else {
            Err(syn::Error::new(
                mode.span(),
                "expected `ui!(retain ...)` or `ui!(patch ...)`",
            ))
        }
    }
}

fn parse_stmts(input: ParseStream<'_>) -> syn::Result<Vec<UiStmt>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        if input.peek(Token![if]) {
            input.parse::<Token![if]>()?;
            let cond = Expr::parse_without_eager_brace(input)?;
            let then_buf;
            braced!(then_buf in input);
            let then_body = parse_stmts(&then_buf)?;
            let else_body = if input.peek(Token![else]) {
                input.parse::<Token![else]>()?;
                let else_buf;
                braced!(else_buf in input);
                Some(parse_stmts(&else_buf)?)
            } else {
                None
            };
            out.push(UiStmt::If {
                cond: Box::new(cond),
                then_body,
                else_body,
            });
        } else if input.peek(Token![match]) {
            input.parse::<Token![match]>()?;
            let scrutinee = Expr::parse_without_eager_brace(input)?;
            let arms_buf;
            braced!(arms_buf in input);
            let mut arms = Vec::new();
            while !arms_buf.is_empty() {
                let pat = Pat::parse_multi(&arms_buf)?;
                arms_buf.parse::<Token![=>]>()?;
                let body_buf;
                braced!(body_buf in arms_buf);
                let stmts = parse_stmts(&body_buf)?;
                let _ = arms_buf.parse::<Token![,]>();
                arms.push((pat, stmts));
            }
            out.push(UiStmt::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            });
        } else if input.peek(Token![for]) {
            input.parse::<Token![for]>()?;
            let pat = Pat::parse_single(input)?;
            input.parse::<Token![in]>()?;
            let iter = Expr::parse_without_eager_brace(input)?;
            let body_buf;
            braced!(body_buf in input);
            let body = parse_stmts(&body_buf)?;
            out.push(UiStmt::For {
                pat: Box::new(pat),
                iter: Box::new(iter),
                body,
            });
        } else if input.peek(LitStr) {
            let lit: LitStr = input.parse()?;
            out.push(UiStmt::Text(Box::new(syn::parse_quote!(#lit))));
        } else if input.peek(syn::token::Brace) {
            let block: Block = input.parse()?;
            out.push(UiStmt::Text(Box::new(syn::parse_quote!(#block))));
        } else {
            let tag: Ident = input.parse()?;
            let tag_str = tag.to_string();
            if !pipit_css::selector::is_allowed_tag(&tag_str) {
                return Err(syn::Error::new(
                    tag.span(),
                    format!("unsupported HTML tag '{tag_str}' in ui!()"),
                ));
            }
            let props = if input.peek(syn::token::Paren) {
                let pbuf;
                parenthesized!(pbuf in input);
                parse_props(&pbuf)?
            } else {
                Vec::new()
            };
            let children = if input.peek(syn::token::Brace) {
                let cbuf;
                braced!(cbuf in input);
                parse_stmts(&cbuf)?
            } else {
                let _ = input.parse::<Token![;]>();
                Vec::new()
            };
            out.push(UiStmt::Element(UiElementStmt {
                tag,
                props,
                children,
            }));
        }
    }
    Ok(out)
}

fn parse_props(input: ParseStream<'_>) -> syn::Result<Vec<UiProp>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        if input.peek(Token![.]) {
            input.parse::<Token![.]>()?;
            let cls: Ident = input.parse()?;
            out.push(UiProp::StaticClass(cls));
        } else if input.peek(Token![#]) {
            input.parse::<Token![#]>()?;
            let id: Ident = input.parse()?;
            out.push(UiProp::StaticId(id));
        } else if input.peek(Token![ref]) {
            input.parse::<Token![ref]>()?;
            input.parse::<Token![=]>()?;
            let expr: Expr = input.parse()?;
            out.push(UiProp::Ref(expr));
        } else {
            let key: Ident = input.parse()?;
            if input.peek(Token![:]) {
                input.parse::<Token![:]>()?;
                let sub = parse_css_prop_ident(input)?;
                input.parse::<Token![=]>()?;
                let expr: Expr = input.parse()?;
                match key.to_string().as_str() {
                    "class" => {
                        let sub_ident = format_ident!("{}", sub.replace('-', "_"));
                        out.push(UiProp::DynClass(sub_ident, expr));
                    }
                    "style" => out.push(UiProp::DynStyle(sub, expr)),
                    "on" if sub == "click" => out.push(UiProp::OnClick(expr)),
                    _ => {
                        return Err(syn::Error::new(
                            key.span(),
                            format!("unsupported ui! property '{key}:{sub}'"),
                        ));
                    }
                }
            } else if key == "text" {
                input.parse::<Token![=]>()?;
                let expr: Expr = input.parse()?;
                out.push(UiProp::Text(expr));
            } else {
                return Err(syn::Error::new(
                    key.span(),
                    format!("unsupported ui! property '{key}'"),
                ));
            }
        }
        let _ = input.parse::<Token![,]>();
    }
    Ok(out)
}

fn parse_css_prop_ident(input: ParseStream<'_>) -> syn::Result<String> {
    let mut out = String::new();
    while input.peek(Token![-]) {
        input.parse::<Token![-]>()?;
        out.push('-');
    }
    let first: Ident = input.parse()?;
    out.push_str(&first.to_string());
    while input.peek(Token![-]) {
        input.parse::<Token![-]>()?;
        out.push('-');
        let next: Ident = input.parse()?;
        out.push_str(&next.to_string());
    }
    Ok(out)
}

pub fn expand_ui_macro(input: UiMacroInput) -> TokenStream {
    match input {
        UiMacroInput::Retain { doc, parent, nodes } => {
            let mut counter = 0usize;
            let stmts = emit_stmts(&nodes, quote! { __ui_parent }, &mut counter);
            quote! {
                {
                    let __ui_parent = #parent;
                    let __ui_doc = &mut (#doc);
                    #(#stmts)*
                }
            }
        }
        UiMacroInput::Patch { doc, patches } => {
            let items: Vec<TokenStream> = patches
                .iter()
                .map(|p| {
                    let node = &p.node;
                    let prop_stmts = emit_props(quote! { __ui_node }, &p.props);
                    quote! {
                        {
                            let __ui_node = #node;
                            #(#prop_stmts)*
                        }
                    }
                })
                .collect();
            quote! {
                {
                    let __ui_doc = &mut (#doc);
                    #(#items)*
                }
            }
        }
    }
}

fn emit_stmts(stmts: &[UiStmt], parent: TokenStream, counter: &mut usize) -> Vec<TokenStream> {
    let mut out = Vec::new();
    for stmt in stmts {
        match stmt {
            UiStmt::Element(el) => {
                *counter += 1;
                let var = format_ident!("__ui_el_{}", *counter);
                let tag = el.tag.to_string();
                let props = emit_props(quote! { #var }, &el.props);
                let children = emit_stmts(&el.children, quote! { #var }, counter);
                out.push(quote! {
                    let #var = __ui_doc.create_element(#parent, #tag);
                    #(#props)*
                    #(#children)*
                });
            }
            UiStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let t = emit_stmts(then_body, parent.clone(), counter);
                if let Some(eb) = else_body {
                    let e = emit_stmts(eb, parent.clone(), counter);
                    out.push(quote! { if #cond { #(#t)* } else { #(#e)* } });
                } else {
                    out.push(quote! { if #cond { #(#t)* } });
                }
            }
            UiStmt::Match { scrutinee, arms } => {
                let arm_ts: Vec<TokenStream> = arms
                    .iter()
                    .map(|(pat, body)| {
                        let b = emit_stmts(body, parent.clone(), counter);
                        quote! { #pat => { #(#b)* } }
                    })
                    .collect();
                out.push(quote! { match #scrutinee { #(#arm_ts)* } });
            }
            UiStmt::For { pat, iter, body } => {
                let b = emit_stmts(body, parent.clone(), counter);
                out.push(quote! {
                    for #pat in #iter {
                        #(#b)*
                    }
                });
            }
            UiStmt::Text(expr) => {
                out.push(quote! {
                    __ui_doc.set_text(#parent, &format!("{}", #expr));
                });
            }
        }
    }
    out
}

fn emit_props(node: TokenStream, props: &[UiProp]) -> Vec<TokenStream> {
    let mut out = Vec::new();
    for prop in props {
        match prop {
            UiProp::StaticClass(c) => {
                let name = c.to_string();
                out.push(quote! { __ui_doc.set_class(#node, #name, true); });
            }
            UiProp::StaticId(id) => {
                let name = id.to_string();
                out.push(quote! { __ui_doc.set_id(#node, Some(#name)); });
            }
            UiProp::Ref(target) => {
                out.push(quote! { *(#target) = #node; });
            }
            UiProp::DynClass(c, expr) => {
                let name = c.to_string().replace('_', "-");
                out.push(quote! { __ui_doc.set_class(#node, #name, #expr); });
            }
            UiProp::DynStyle(prop, expr) => {
                out.push(
                    quote! { __ui_doc.set_inline_style(#node, #prop, &format!("{}", #expr)); },
                );
            }
            UiProp::OnClick(expr) => {
                out.push(quote! { __ui_doc.set_on_click(#node, #expr); });
            }
            UiProp::Text(expr) => {
                out.push(quote! { __ui_doc.set_text(#node, &format!("{}", #expr)); });
            }
        }
    }
    out
}
