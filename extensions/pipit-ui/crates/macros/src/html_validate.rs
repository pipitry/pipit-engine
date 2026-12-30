//! HTML attribute primitive whitelist and single-pass entity decoding.

use crate::html::{HtmlError, HtmlLoc};

/// Strictly enforce the 4 allowed declarative binding primitives.
pub(crate) fn validate_attr_primitive(
    name: &str,
    value: &str,
    loc: &HtmlLoc,
) -> Result<(), HtmlError> {
    if name.starts_with("on") && !name.starts_with("on:") {
        return Err(HtmlError::new(
            &loc.file,
            loc.line,
            loc.col,
            format!("inline JS event attribute '{name}' is forbidden; use on:click or on:action"),
        ));
    }
    if let Some(ev) = name.strip_prefix("on:") {
        if !matches!(ev, "click" | "action") {
            return Err(HtmlError::new(
                &loc.file,
                loc.line,
                loc.col,
                format!("unsupported event binding '{name}' (only on:click and on:action)"),
            ));
        }
        if value.trim().is_empty() || value.contains(';') || value.contains('{') {
            return Err(HtmlError::new(
                &loc.file,
                loc.line,
                loc.col,
                format!("event binding '{name}' must be a declarative Action expression"),
            ));
        }
        return Ok(());
    }
    if name.starts_with("p-") {
        match name {
            "p-if" => {
                let v = value.trim();
                let ok = if let Some((lhs, rhs)) = v.split_once(" as ") {
                    is_declarative_path(lhs.trim()) && is_ident(rhs.trim())
                } else {
                    is_declarative_path(v.strip_prefix('!').unwrap_or(v).trim())
                };
                if !ok {
                    return Err(HtmlError::new(
                        &loc.file,
                        loc.line,
                        loc.col,
                        format!(
                            "invalid p-if expression '{value}' (expected 'cond' or 'opt as val')"
                        ),
                    ));
                }
            }
            "p-for" => {
                let Some((item, list)) = value.split_once(" in ") else {
                    return Err(HtmlError::new(
                        &loc.file,
                        loc.line,
                        loc.col,
                        format!("invalid p-for '{value}' (expected 'item in list')"),
                    ));
                };
                if !is_ident(item.trim()) || !is_declarative_path(list.trim()) {
                    return Err(HtmlError::new(
                        &loc.file,
                        loc.line,
                        loc.col,
                        format!("invalid p-for '{value}' (expected 'item in list')"),
                    ));
                }
            }
            "p-key" => {
                if !is_declarative_path(value.trim()) {
                    return Err(HtmlError::new(
                        &loc.file,
                        loc.line,
                        loc.col,
                        format!("invalid p-key path '{value}'"),
                    ));
                }
            }
            _ => {
                return Err(HtmlError::new(
                    &loc.file,
                    loc.line,
                    loc.col,
                    format!("unsupported directive '{name}' (only p-if, p-for, p-key)"),
                ));
            }
        }
        return Ok(());
    }
    if let Some(rest) = name.strip_prefix(':') {
        let valid_target = if let Some(cls) = rest.strip_prefix("class:") {
            !cls.is_empty()
                && cls
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        } else if let Some(prop) = rest.strip_prefix("style:") {
            !prop.is_empty()
                && (prop.starts_with("--")
                    || pipit_css::properties::lookup_longhand(&prop.to_ascii_lowercase()).is_some())
        } else {
            matches!(rest, "id" | "src" | "disabled" | "checked")
        };
        if !valid_target {
            return Err(HtmlError::new(
                &loc.file,
                loc.line,
                loc.col,
                format!(
                    "unsupported dynamic binding '{name}' (allowed: :class:<name>, :style:<css-prop>, :id, :src, :disabled, :checked)"
                ),
            ));
        }
        if !is_declarative_path(value.trim().strip_prefix('!').unwrap_or(value.trim())) {
            return Err(HtmlError::new(
                &loc.file,
                loc.line,
                loc.col,
                format!("dynamic binding '{name}=\"{value}\"' must reference a simple field path"),
            ));
        }
        return Ok(());
    }
    match name {
        "slot-id" => validate_slot_id_attr(value, loc),
        "id" | "class" | "part" | "src" | "disabled" | "checked" | "role" | "aria-label" => Ok(()),
        _ if name.starts_with("data-") => Ok(()),
        _ => Err(HtmlError::new(
            &loc.file,
            loc.line,
            loc.col,
            format!("unsupported HTML attribute '{name}'"),
        )),
    }
}

fn validate_slot_id_attr(value: &str, loc: &HtmlLoc) -> Result<(), HtmlError> {
    if is_valid_slot_id(value) {
        Ok(())
    } else {
        Err(HtmlError::new(
            &loc.file,
            loc.line,
            loc.col,
            format!(
                "invalid slot-id '{value}' (must be a non-empty identifier using ASCII letters, digits, '-', '_', or ':')"
            ),
        ))
    }
}

pub fn is_valid_slot_id(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphanumeric() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}

pub fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn is_declarative_path(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(is_ident)
}

/// Single-pass HTML entity decoder for standard named and numeric entities.
pub fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let matched = [
            ("&amp;", "&"),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&#39;", "'"),
            ("&apos;", "'"),
        ]
        .into_iter()
        .find(|&(entity, _)| after.starts_with(entity));
        if let Some((entity, replacement)) = matched {
            out.push_str(replacement);
            rest = &after[entity.len()..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}
