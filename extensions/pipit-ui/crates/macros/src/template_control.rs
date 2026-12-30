//! `p-if` and `p-for` control-flow codegen helpers for `#[derive(UiTemplate)]`.

use crate::html::{HtmlAttr, HtmlElement, HtmlError};
use crate::template::{Codegen, Scope};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::Ident;

struct SubtreeOutput {
    struct_ident: Ident,
    root_field: Ident,
    field_names: Vec<Ident>,
    mount_stmts: Vec<TokenStream>,
    patch_stmts: Vec<TokenStream>,
}

struct AnchoredSlot {
    host_acc: TokenStream,
    anchor_acc: TokenStream,
    payload_acc: TokenStream,
    anchor_field: Ident,
}

impl Codegen<'_> {
    fn compile_sub_struct(
        &mut self,
        kind: &str,
        el: &HtmlElement,
        parent_expr: TokenStream,
        before_anchor: Option<TokenStream>,
        scope: &Scope<'_>,
        state_prefix: TokenStream,
    ) -> Result<SubtreeOutput, String> {
        let struct_ident = format_ident!("Pipit{}{kind}{}", self.struct_name, *self.counter);
        let vis = self.vis;
        let mut sub = Codegen::new(self.shared, self.counter, self.helper_structs, state_prefix);
        sub.in_control_flow = true;
        let root_field = sub.emit_element(el, parent_expr, before_anchor, scope, false)?;
        let sub_fields = sub.state_fields;
        let field_names = sub.state_field_names;
        let mount_stmts = sub.mount_stmts;
        let patch_stmts = sub.patch_stmts;
        self.helper_structs.push(quote! {
            #vis struct #struct_ident {
                #(#sub_fields,)*
            }
        });
        Ok(SubtreeOutput {
            struct_ident,
            root_field,
            field_names,
            mount_stmts,
            patch_stmts,
        })
    }

    fn alloc_anchored_slot(
        &mut self,
        prefix: &str,
        payload_name: &str,
        payload_ty: TokenStream,
        payload_init: TokenStream,
        parent_expr: TokenStream,
    ) -> AnchoredSlot {
        let dom = self.dom;
        let host_field = self.next_ident(&format!("{prefix}_host"));
        let anchor_field = self.next_ident(&format!("{prefix}_anchor"));
        let payload_field = self.next_ident(payload_name);

        self.state_fields
            .push(quote! { pub #host_field: #dom::NodeId });
        self.state_field_names.push(host_field.clone());
        self.state_fields
            .push(quote! { pub #anchor_field: #dom::NodeId });
        self.state_field_names.push(anchor_field.clone());
        self.state_fields
            .push(quote! { pub #payload_field: #payload_ty });
        self.state_field_names.push(payload_field.clone());

        self.mount_stmts
            .push(quote! { let #host_field = #parent_expr; });
        self.mount_stmts
            .push(quote! { let #anchor_field = doc.create_anchor(#host_field); });
        self.mount_stmts
            .push(quote! { let #payload_field = #payload_init; });

        AnchoredSlot {
            host_acc: self.state_access(&host_field),
            anchor_acc: self.state_access(&anchor_field),
            payload_acc: self.state_access(&payload_field),
            anchor_field,
        }
    }

    pub(crate) fn emit_if_element(
        &mut self,
        el: &HtmlElement,
        if_attr: &HtmlAttr,
        parent_expr: TokenStream,
        scope: &Scope<'_>,
    ) -> Result<Ident, String> {
        let raw = if_attr.value.trim();
        let (guard, child_binding) = if let Some((opt_path, binding)) = raw.split_once(" as ") {
            let opt_expr = self.resolve_path(opt_path, scope, &if_attr.loc)?;
            let bind_name = binding.trim().to_owned();
            let bind_ident = format_ident!("{bind_name}");
            (
                quote! { if let Some(#bind_ident) = (#opt_expr).as_ref() },
                Some(bind_name),
            )
        } else {
            let cond_expr = self.resolve_path(raw, scope, &if_attr.loc)?;
            (quote! { if (#cond_expr) }, None)
        };

        let branch_scope = match &child_binding {
            Some(v) => Scope::Local {
                var: v,
                parent: scope,
            },
            None => match scope {
                Scope::Root => Scope::Root,
                Scope::Local { var, parent } => Scope::Local { var, parent },
            },
        };

        let sub = self.compile_sub_struct(
            "IfState",
            el,
            quote! { __if_host },
            Some(quote! { __if_anchor }),
            &branch_scope,
            quote! { __if_state },
        )?;
        let SubtreeOutput {
            struct_ident: branch_struct,
            root_field,
            field_names: sub_names,
            mount_stmts: sub_mount,
            patch_stmts: sub_patch,
        } = sub;
        let AnchoredSlot {
            host_acc,
            anchor_acc,
            payload_acc: branch_acc,
            anchor_field,
        } = self.alloc_anchored_slot(
            "if",
            "if_branch",
            quote! { Option<#branch_struct> },
            quote! { None },
            parent_expr,
        );

        self.patch_stmts.push(quote! {
            #guard {
                let __if_state = #branch_acc.get_or_insert_with(|| {
                    let __if_host = #host_acc;
                    let __if_anchor = #anchor_acc;
                    #(#sub_mount)*
                    #branch_struct {
                        #(#sub_names,)*
                    }
                });
                #(#sub_patch)*
            } else if let Some(__old_branch) = #branch_acc.take() {
                doc.remove_node(__old_branch.#root_field);
            }
        });

        Ok(anchor_field)
    }

    pub(crate) fn emit_for_element(
        &mut self,
        el: &HtmlElement,
        for_attr: &HtmlAttr,
        parent_expr: TokenStream,
        scope: &Scope<'_>,
    ) -> Result<Ident, String> {
        let dom = self.dom;
        let (item_var, list_path) = for_attr.value.split_once(" in ").unwrap();
        let item_var = item_var.trim();
        let list_expr = self.resolve_path(list_path.trim(), scope, &for_attr.loc)?;
        let key_attr = el.attrs.iter().find(|a| a.name == "p-key").ok_or_else(|| {
            HtmlError::new(
                &for_attr.loc.file,
                for_attr.loc.line,
                for_attr.loc.col,
                "p-for requires a matching p-key=\"item.id\" attribute for in-place NodeId reuse",
            )
            .to_string()
        })?;
        let item_scope = Scope::Local {
            var: item_var,
            parent: scope,
        };
        let key_expr = self.resolve_path(&key_attr.value, &item_scope, &key_attr.loc)?;
        let item_ident = format_ident!("{item_var}");

        let same_el_if = el.attrs.iter().find(|a| a.name == "p-if");
        let (iter_expr, inner_bind_name, inner_bind_pat) = if let Some(if_attr) = same_el_if {
            let raw = if_attr.value.trim();
            if let Some((opt_path, binding)) = raw.split_once(" as ") {
                let opt_expr = self.resolve_path(opt_path, &item_scope, &if_attr.loc)?;
                let bname = binding.trim().to_owned();
                let bident = format_ident!("{bname}");
                (
                    quote! {
                        (#list_expr).iter().filter_map(|#item_ident| {
                            (#opt_expr).as_ref().map(|#bident| (format!("{}", #key_expr), (#item_ident, #bident)))
                        })
                    },
                    Some(bname),
                    quote! { (#item_ident, #bident) },
                )
            } else {
                let cond_expr = self.resolve_path(raw, &item_scope, &if_attr.loc)?;
                (
                    quote! {
                        (#list_expr).iter().filter(|#item_ident| (#cond_expr)).map(|#item_ident| (format!("{}", #key_expr), #item_ident))
                    },
                    None,
                    quote! { #item_ident },
                )
            }
        } else {
            (
                quote! { (#list_expr).iter().map(|#item_ident| (format!("{}", #key_expr), #item_ident)) },
                None,
                quote! { #item_ident },
            )
        };

        let body_scope = match &inner_bind_name {
            Some(v) => Scope::Local {
                var: v,
                parent: &item_scope,
            },
            None => Scope::Local {
                var: item_var,
                parent: scope,
            },
        };

        let sub = self.compile_sub_struct(
            "ItemState",
            el,
            quote! { __parent },
            None,
            &body_scope,
            quote! { __item_state },
        )?;
        let item_struct = &sub.struct_ident;
        let slot = self.alloc_anchored_slot(
            "list",
            "list",
            quote! { #dom::KeyedList<String, #item_struct> },
            quote! { #dom::KeyedList::default() },
            parent_expr,
        );
        let host_acc = slot.host_acc;
        let anchor_acc = slot.anchor_acc;
        let list_acc = slot.payload_acc;
        let sub_mount = sub.mount_stmts;
        let sub_patch = sub.patch_stmts;
        let sub_names = sub.field_names;
        let root_field = sub.root_field;

        self.patch_stmts.push(quote! {
            #list_acc.reconcile_before(
                doc,
                #host_acc,
                Some(#anchor_acc),
                #iter_expr,
                |doc, __parent, &#inner_bind_pat| {
                    #(#sub_mount)*
                    let mut __item_state = #item_struct {
                        #(#sub_names,)*
                    };
                    #(#sub_patch)*
                    (__item_state.#root_field, __item_state)
                },
                |doc, __item_state, &#inner_bind_pat| {
                    #(#sub_patch)*
                },
            );
        });

        Ok(slot.anchor_field)
    }
}
