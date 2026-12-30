//! CSS `calc()`/`min()`/`max()`/`clamp()`/`env()` parser and `var()` syntax validator.

use super::{CalcExpr, SafeAreaInset, parse_finite_f32, parse_length, split_commas};
use crate::{CssError, SourceLoc};

const MAX_CALC_DEPTH: u8 = 32;
const MAX_VAR_SYNTAX_DEPTH: u8 = 32;

pub(crate) fn strip_call<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let prefix_len = name.len();
    if bytes.len() > prefix_len + 1
        && bytes[..prefix_len].eq_ignore_ascii_case(name.as_bytes())
        && bytes[prefix_len] == b'('
        && bytes[bytes.len() - 1] == b')'
    {
        let mut depth = 0u32;
        for (idx, &b) in bytes[prefix_len..].iter().enumerate() {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return (prefix_len + idx == bytes.len() - 1)
                            .then(|| s[prefix_len + 1..bytes.len() - 1].trim());
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn parse_variadic_calc_args(
    inner: &str,
    fn_name: &str,
    loc: &SourceLoc,
    depth: u8,
) -> Result<Vec<CalcExpr>, CssError> {
    let args = split_commas(inner)
        .into_iter()
        .map(|arg| parse_add_sub(arg, loc, depth))
        .collect::<Result<Vec<_>, _>>()?;
    if args.is_empty() {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            format!("{fn_name}() requires at least one argument"),
        ));
    }
    Ok(args)
}

pub fn parse_calc_expr(raw: &str, loc: &SourceLoc) -> Result<CalcExpr, CssError> {
    parse_calc_expr_depth(raw, loc, 0)
}

fn check_calc_depth(depth: u8, loc: &SourceLoc) -> Result<(), CssError> {
    if depth > MAX_CALC_DEPTH {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "calc() expression nesting exceeds maximum depth",
        ));
    }
    Ok(())
}

fn parse_calc_expr_depth(raw: &str, loc: &SourceLoc, depth: u8) -> Result<CalcExpr, CssError> {
    check_calc_depth(depth, loc)?;
    let s = raw.trim();
    if s.is_empty() {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "empty calc() expression",
        ));
    }
    if let Some(expr) = try_parse_calc_call(s, loc, depth + 1)? {
        return Ok(expr);
    }
    parse_add_sub(s, loc, depth + 1)
}

fn try_parse_calc_call(s: &str, loc: &SourceLoc, depth: u8) -> Result<Option<CalcExpr>, CssError> {
    if let Some(inner) = strip_call(s, "calc") {
        return Ok(Some(parse_add_sub(inner, loc, depth)?));
    }
    if let Some(inner) = strip_call(s, "min") {
        return Ok(Some(CalcExpr::Min(parse_variadic_calc_args(
            inner, "min", loc, depth,
        )?)));
    }
    if let Some(inner) = strip_call(s, "max") {
        return Ok(Some(CalcExpr::Max(parse_variadic_calc_args(
            inner, "max", loc, depth,
        )?)));
    }
    if let Some(inner) = strip_call(s, "clamp") {
        let args = split_commas(inner);
        if args.len() != 3 {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                "clamp() requires exactly 3 arguments",
            ));
        }
        return Ok(Some(CalcExpr::Clamp(
            Box::new(parse_add_sub(args[0], loc, depth)?),
            Box::new(parse_add_sub(args[1], loc, depth)?),
            Box::new(parse_add_sub(args[2], loc, depth)?),
        )));
    }
    if let Some(inner) = strip_call(s, "env") {
        let args = split_commas(inner);
        let inset = match args.first().copied().unwrap_or_default() {
            "safe-area-inset-top" => SafeAreaInset::Top,
            "safe-area-inset-right" => SafeAreaInset::Right,
            "safe-area-inset-bottom" => SafeAreaInset::Bottom,
            "safe-area-inset-left" => SafeAreaInset::Left,
            other => {
                return Err(CssError::new(
                    loc.file.clone(),
                    loc.line,
                    loc.col,
                    format!("unsupported env() variable '{other}'"),
                ));
            }
        };
        let fallback = if let Some(fb) = args.get(1) {
            Some(Box::new(parse_add_sub(fb, loc, depth)?))
        } else {
            None
        };
        return Ok(Some(CalcExpr::Env(inset, fallback)));
    }
    Ok(None)
}

fn find_top_level_op(s: &str, ops: &[u8], require_spaces: bool) -> Option<(usize, u8)> {
    let mut depth = 0u32;
    let bytes = s.as_bytes();
    let mut split_at = None;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if depth == 0
                && ops.contains(&b)
                && (!require_spaces
                    || (i > 0
                        && bytes[i - 1].is_ascii_whitespace()
                        && i + 1 < bytes.len()
                        && bytes[i + 1].is_ascii_whitespace())) =>
            {
                split_at = Some((i, b));
            }
            _ => {}
        }
    }
    split_at
}

fn parse_binary_level(
    s: &str,
    ops: [u8; 2],
    require_spaces: bool,
    parse_next: fn(&str, &SourceLoc, u8) -> Result<CalcExpr, CssError>,
    build: fn(u8, CalcExpr, CalcExpr) -> CalcExpr,
    loc: &SourceLoc,
    depth: u8,
) -> Result<CalcExpr, CssError> {
    check_calc_depth(depth, loc)?;
    let s = s.trim();
    if let Some((idx, op)) = find_top_level_op(s, &ops, require_spaces) {
        let lhs = parse_binary_level(
            &s[..idx],
            ops,
            require_spaces,
            parse_next,
            build,
            loc,
            depth + 1,
        )?;
        let rhs = parse_next(&s[idx + 1..], loc, depth + 1)?;
        return Ok(build(op, lhs, rhs));
    }
    parse_next(s, loc, depth)
}

fn parse_add_sub(s: &str, loc: &SourceLoc, depth: u8) -> Result<CalcExpr, CssError> {
    parse_binary_level(
        s,
        *b"+-",
        true,
        parse_mul_div,
        |op, l, r| {
            if op == b'+' {
                CalcExpr::Add(Box::new(l), Box::new(r))
            } else {
                CalcExpr::Sub(Box::new(l), Box::new(r))
            }
        },
        loc,
        depth,
    )
}

fn parse_mul_div(s: &str, loc: &SourceLoc, depth: u8) -> Result<CalcExpr, CssError> {
    parse_binary_level(
        s,
        *b"*/",
        false,
        parse_atom,
        |op, l, r| {
            if op == b'*' {
                CalcExpr::Mul(Box::new(l), Box::new(r))
            } else {
                CalcExpr::Div(Box::new(l), Box::new(r))
            }
        },
        loc,
        depth,
    )
}

fn parse_atom(s: &str, loc: &SourceLoc, depth: u8) -> Result<CalcExpr, CssError> {
    check_calc_depth(depth, loc)?;
    let s = s.trim();
    if s.is_empty() {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "missing operand in calc() expression",
        ));
    }
    if let Some(inner) = strip_call(s, "") {
        return parse_add_sub(inner, loc, depth + 1);
    }
    if let Some(expr) = try_parse_calc_call(s, loc, depth + 1)? {
        return Ok(expr);
    }
    if let Some(n) = parse_finite_f32(s) {
        return Ok(CalcExpr::Number(n));
    }
    Ok(CalcExpr::Length(parse_length(s, loc)?))
}

/// Validate that every `var(...)` call in `raw` has balanced parentheses, a valid `--*` name,
/// and bounded nesting depth.
pub fn validate_var_syntax(raw: &str, loc: &SourceLoc) -> Result<(), CssError> {
    validate_var_syntax_depth(raw, loc, 0)
}

fn validate_var_syntax_depth(raw: &str, loc: &SourceLoc, nest: u8) -> Result<(), CssError> {
    if nest > MAX_VAR_SYNTAX_DEPTH {
        return Err(CssError::new(
            loc.file.clone(),
            loc.line,
            loc.col,
            "var() fallback nesting exceeds maximum depth",
        ));
    }
    let mut cursor = raw;
    while let Some(pos) = find_var_call(cursor) {
        let after = &cursor[pos + 4..];
        let mut depth = 1u32;
        let mut end = None;
        for (i, b) in after.bytes().enumerate() {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end_idx) = end else {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("unclosed var() call in '{raw}'"),
            ));
        };
        let inner = after[..end_idx].trim();
        let (var_name, fallback) = if let Some(comma) = inner.find(',') {
            (inner[..comma].trim(), Some(inner[comma + 1..].trim()))
        } else {
            (inner, None)
        };
        let valid_name = var_name.starts_with("--")
            && var_name.len() > 2
            && var_name[2..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        if !valid_name {
            return Err(CssError::new(
                loc.file.clone(),
                loc.line,
                loc.col,
                format!("invalid var() custom property name '{var_name}'"),
            ));
        }
        if let Some(fb) = fallback {
            validate_var_syntax_depth(fb, loc, nest + 1)?;
        }
        cursor = &after[end_idx + 1..];
    }
    Ok(())
}

pub fn contains_var_call(raw: &str) -> bool {
    find_var_call(raw).is_some()
}

pub fn find_var_call(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    for i in 0..=bytes.len() - 4 {
        if bytes[i..i + 4].eq_ignore_ascii_case(b"var(")
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'-' | b'_')))
        {
            return Some(i);
        }
    }
    None
}
