//! Attribute, strict `on:click`/`on:action` AST validation, and text interpolation helpers.

use crate::html::{HtmlAttr, HtmlError, HtmlLoc, TextPart};
use crate::template::{Codegen, Scope};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Expr, Ident};

impl Codegen<'_> {
    /// Emit static attributes into `mount_out` and dynamic attributes / events ONLY into `patch_out`.
    pub(crate) fn emit_attr_expr(
        &self,
        mount_node: &Ident,
        patch_node: &TokenStream,
        attr: &HtmlAttr,
        scope: &Scope<'_>,
        mount_out: &mut Vec<TokenStream>,
        patch_out: &mut Vec<TokenStream>,
    ) -> Result<(), String> {
        let dom = self.dom;
        let action_ty = self.action;
        let name = attr.name.as_str();
        let val = attr.value.as_str();
        match name {
            "p-if" | "p-for" | "p-key" => {}
            "id" => mount_out.push(quote! { doc.set_id(#mount_node, Some(#val)); }),
            "class" => mount_out.push(quote! { doc.set_classes(#mount_node, #val); }),
            "part" => mount_out.push(quote! { doc.set_part(#mount_node, Some(#val)); }),
            "src" => mount_out.push(quote! { doc.set_image_src(#mount_node, Some(#val)); }),
            "slot-id" => {
                mount_out.push(quote! {
                    doc.set_custom_slot(#mount_node, Some(#dom::CustomSlotId(#val.to_owned())));
                });
            }
            "disabled" => mount_out.push(quote! { doc.set_disabled(#mount_node, true); }),
            "checked" => mount_out.push(quote! { doc.set_checked(#mount_node, true); }),
            "role" | "aria-label" => {}
            _ if name.starts_with("data-") => {}
            _ if name.starts_with(":class:") => {
                let class_name = &name[":class:".len()..];
                let expr = self.resolve_path(val, scope, &attr.loc)?;
                patch_out.push(quote! { doc.set_class(#patch_node, #class_name, #expr); });
            }
            _ if name.starts_with(":style:") => {
                let css_prop = &name[":style:".len()..];
                let expr = self.resolve_path(val, scope, &attr.loc)?;
                patch_out.push(quote! {
                    doc.set_inline_style(#patch_node, #css_prop, &format!("{}", #expr));
                });
            }
            ":id" => {
                let expr = self.resolve_path(val, scope, &attr.loc)?;
                patch_out.push(quote! { doc.set_id(#patch_node, Some(&format!("{}", #expr))); });
            }
            ":src" => {
                let expr = self.resolve_path(val, scope, &attr.loc)?;
                patch_out
                    .push(quote! { doc.set_image_src(#patch_node, Some(&format!("{}", #expr))); });
            }
            ":disabled" => {
                let expr = self.resolve_path(val, scope, &attr.loc)?;
                patch_out.push(quote! { doc.set_disabled(#patch_node, #expr); });
            }
            ":checked" => {
                let expr = self.resolve_path(val, scope, &attr.loc)?;
                patch_out.push(quote! { doc.set_checked(#patch_node, #expr); });
            }
            "on:click" | "on:action" => {
                let mut expr: Expr = syn::parse_str(val).map_err(|e| {
                    HtmlError::new(
                        &attr.loc.file,
                        attr.loc.line,
                        attr.loc.col,
                        format!("invalid action expression '{val}': {e}"),
                    )
                    .to_string()
                })?;
                validate_and_canonicalize_action_expr(&mut expr, action_ty, &attr.loc)?;
                patch_out.push(quote! {
                    {
                        let __pipit_action: #action_ty = (#expr).clone();
                        doc.set_on_click(#patch_node, __pipit_action);
                    }
                });
            }
            other => {
                return Err(HtmlError::new(
                    &attr.loc.file,
                    attr.loc.line,
                    attr.loc.col,
                    format!("unsupported attribute '{other}'"),
                )
                .to_string());
            }
        }
        Ok(())
    }

    pub(crate) fn emit_text_expr(
        &self,
        parts: &[TextPart],
        scope: &Scope<'_>,
    ) -> Result<TokenStream, String> {
        if parts.len() == 1 {
            return match &parts[0] {
                TextPart::Literal(s) => {
                    let t = s.trim();
                    Ok(quote! { #t })
                }
                TextPart::Interp { expr, loc } => {
                    let e = self.resolve_path(expr, scope, loc)?;
                    Ok(quote! { format!("{}", #e) })
                }
            };
        }
        let mut fmt_str = String::new();
        let mut args = Vec::new();
        for part in parts {
            match part {
                TextPart::Literal(s) => {
                    for ch in s.chars() {
                        if ch == '{' {
                            fmt_str.push_str("{{");
                        } else if ch == '}' {
                            fmt_str.push_str("}}");
                        } else {
                            fmt_str.push(ch);
                        }
                    }
                }
                TextPart::Interp { expr, loc } => {
                    fmt_str.push_str("{}");
                    args.push(self.resolve_path(expr, scope, loc)?);
                }
            }
        }
        let trimmed = fmt_str.trim();
        Ok(quote! { format!(#trimmed, #(#args),*) })
    }
}

/// Strictly whitelist declarative action expressions in `on:click` / `on:action` and
/// canonicalize `Some`/`None` payload wrappers to absolute `::core::option::Option::*` paths.
fn validate_and_canonicalize_action_expr(
    expr: &mut Expr,
    action_ty: &syn::Path,
    loc: &HtmlLoc,
) -> Result<(), String> {
    let expected_type = action_ty
        .segments
        .last()
        .map(|s| s.ident.to_string())
        .unwrap_or_default();
    let check_variant_path = |path: &syn::Path| -> Result<(), String> {
        let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        if segs.len() < 2 {
            return Err(reject_action(
                loc,
                &format!("on:click variant must be qualified with '{expected_type}::Variant'"),
            ));
        }
        let variant = segs.last().unwrap();
        let owner = &segs[segs.len() - 2];
        let is_pascal = variant
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase());
        if !is_pascal || (owner != &expected_type && owner != "Action") {
            return Err(reject_action(
                loc,
                &format!(
                    "on:click must construct a variant of '{expected_type}' (got '{}')",
                    segs.join("::")
                ),
            ));
        }
        Ok(())
    };
    match expr {
        Expr::Path(p) if p.qself.is_none() => {
            if p.path.segments.len() >= 2 {
                check_variant_path(&p.path)?;
            }
            Ok(())
        }
        Expr::Field(_) => validate_and_canonicalize_action_arg(expr, loc),
        Expr::Call(call) => {
            let Expr::Path(p) = call.func.as_ref() else {
                return Err(reject_action(
                    loc,
                    "on:click call must be an enum variant constructor path",
                ));
            };
            if p.qself.is_some() {
                return Err(reject_action(
                    loc,
                    "on:click call cannot use qualified self syntax",
                ));
            }
            check_variant_path(&p.path)?;
            for arg in &mut call.args {
                validate_and_canonicalize_action_arg(arg, loc)?;
            }
            Ok(())
        }
        Expr::Struct(st) => {
            if st.qself.is_some() || st.rest.is_some() {
                return Err(reject_action(
                    loc,
                    "on:click struct variant cannot use struct update syntax or qself",
                ));
            }
            check_variant_path(&st.path)?;
            for field in &mut st.fields {
                validate_and_canonicalize_action_arg(&mut field.expr, loc)?;
            }
            Ok(())
        }
        _ => Err(reject_action(
            loc,
            "on:click only allows enum variant paths/constructors and simple payload fields",
        )),
    }
}

fn is_option_variant_path(path: &syn::Path, variant: &str) -> bool {
    let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    matches!(segs.as_slice(), [a] if a == variant)
        || matches!(segs.as_slice(), [a, b] if a == "Option" && b == variant)
        || matches!(
            segs.as_slice(),
            [a, b, c, d]
                if (a == "core" || a == "std") && b == "option" && c == "Option" && d == variant
        )
}

fn is_allowed_payload_path(path: &syn::Path) -> bool {
    if is_option_variant_path(path, "None") {
        return true;
    }
    let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    matches!(
        segs.as_slice(),
        [single] if single.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
    )
}

fn validate_and_canonicalize_action_arg(expr: &mut Expr, loc: &HtmlLoc) -> Result<(), String> {
    match expr {
        Expr::Path(p) if p.qself.is_none() => {
            if is_allowed_payload_path(&p.path) {
                if is_option_variant_path(&p.path, "None") {
                    p.path = syn::parse_quote!(::core::option::Option::None);
                }
                Ok(())
            } else {
                Err(reject_action(
                    loc,
                    "only local/field bindings or Option::None are allowed as on:click payload paths",
                ))
            }
        }
        Expr::Lit(_) => Ok(()),
        Expr::Field(f) => validate_and_canonicalize_action_arg(&mut f.base, loc),
        Expr::Reference(r) => validate_and_canonicalize_action_arg(&mut r.expr, loc),
        Expr::MethodCall(m) => {
            let name = m.method.to_string();
            if matches!(name.as_str(), "clone" | "to_owned" | "to_string") && m.args.is_empty() {
                validate_and_canonicalize_action_arg(&mut m.receiver, loc)
            } else {
                Err(reject_action(
                    loc,
                    &format!(
                        "method '.{name}()' is forbidden in on:click; only .clone()/.to_owned()/.to_string() allowed"
                    ),
                ))
            }
        }
        Expr::Call(call) => {
            let Expr::Path(p) = call.func.as_mut() else {
                return Err(reject_action(
                    loc,
                    "unsupported call inside on:click payload",
                ));
            };
            if p.qself.is_some() || !is_option_variant_path(&p.path, "Some") || call.args.len() != 1
            {
                return Err(reject_action(
                    loc,
                    "only Option::Some(...) is allowed as a nested call inside on:click payload",
                ));
            }
            p.path = syn::parse_quote!(::core::option::Option::Some);
            validate_and_canonicalize_action_arg(&mut call.args[0], loc)
        }
        _ => Err(reject_action(
            loc,
            "unsupported expression inside on:click payload (arbitrary Rust expressions are forbidden)",
        )),
    }
}

fn reject_action(loc: &HtmlLoc, detail: &str) -> String {
    HtmlError::new(&loc.file, loc.line, loc.col, detail).to_string()
}
