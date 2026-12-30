//! Token-aware projections shared by the source gates. Masking preserves byte offsets.
use crate::{Context, Result, ensure};
use rustc_lexer::{LiteralKind as L, TokenKind as K};
use std::ops::Range;
use syn::{Attribute, Meta, Token, ext::IdentExt, parse::Parser, punctuated::Punctuated};

type Predicates = Punctuated<Meta, Token![,]>;

fn requires_test(pred: &Meta) -> bool {
    match pred {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => {
            let Ok(args) = list.parse_args_with(Predicates::parse_terminated) else {
                return false;
            };
            if list.path.is_ident("all") {
                args.iter().any(requires_test)
            } else {
                !args.is_empty() && args.iter().all(requires_test)
            }
        }
        _ => false,
    }
}

pub(crate) fn test_only(attr: &Attribute) -> bool {
    matches!(attr.style, syn::AttrStyle::Outer)
        && attr.path().is_ident("cfg")
        && attr
            .parse_args_with(Predicates::parse_terminated)
            .is_ok_and(|args| args.len() == 1 && requires_test(&args[0]))
}

// Only exempt test-named source files when all their incoming module edges
// are test-only. Ordinary filenames keep their existing stronger checks.
pub fn production(path: &str, fixtures: &std::collections::BTreeSet<String>) -> bool {
    loose_candidate(path)
        && !((path.ends_with("_tests.rs") || path.ends_with("/tests.rs"))
            && fixtures.contains(path))
}
/// Fallback for loose files only. Cargo-reachable production sources take precedence.
pub fn loose_candidate(path: &str) -> bool {
    path.ends_with(".rs")
        && (path.starts_with("src/")
            || path.starts_with("crates/")
            || path.starts_with("extensions/")
            || path.starts_with("tools/")
            || path == "build.rs")
        && !path.split('/').any(|p| {
            matches!(
                p,
                "tests" | "benches" | "examples" | "benchmark" | "benchmark.rs"
            )
        })
}
pub fn tokens(s: &str) -> impl Iterator<Item = (usize, K, &str)> {
    let mut pos = 0;
    std::iter::from_fn(move || {
        let i = pos;
        let rest = &s[i..];
        if rest.is_empty() {
            return None;
        }
        // This lexer predates C strings. Tokenize the quoted portion as a
        // string, retaining the prefix in the original byte range.
        let prefix = usize::from(
            rest.starts_with("c\"")
                || rest.starts_with("cr") && rest[2..].trim_start_matches('#').starts_with('"'),
        );
        let token = rustc_lexer::first_token(&rest[prefix..]);
        pos += prefix + token.len;
        Some((i, token.kind, &s[i..pos]))
    })
}
pub fn masked(src: &str, literal: Option<u8>) -> String {
    let mut out = src.as_bytes().to_vec();
    for (i, k, s) in tokens(src) {
        let string = matches!(
            k,
            K::Literal {
                kind: L::Str { .. }
                    | L::RawStr { .. }
                    | L::ByteStr { .. }
                    | L::RawByteStr { .. }
                    | L::Char { .. }
                    | L::Byte { .. },
                ..
            }
        );
        if string || matches!(k, K::LineComment | K::BlockComment { .. }) {
            for c in &mut out[i..i + s.len()] {
                if *c != b'\n' {
                    *c = b' ';
                }
            }
            if string && let Some(marker) = literal {
                // The original duplication policy tokenized byte chars as b0.
                if marker == b'0' && s.starts_with("b'") {
                    out[i] = b'b';
                    out[i + 1] = marker;
                } else {
                    out[i] = marker;
                }
            }
        }
    }
    String::from_utf8(out).unwrap()
}
pub fn end(s: &str, start: usize) -> usize {
    let open = s.as_bytes()[start];
    let close = match open {
        b'{' => b'}',
        b'(' => b')',
        b'[' => b']',
        _ => return start + 1,
    };
    let mut depth = 0;
    for (i, &c) in s.as_bytes().iter().enumerate().skip(start) {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
    }
    s.len()
}
pub fn block(s: &str, start: usize) -> &str {
    &s[start..end(s, start)]
}
// Preserve byte offsets for both projections, skipping *whole* attributes,
// even unknown or inner ones. Their arguments are not item directives.
pub(crate) fn attributes<'a>(
    src: &'a str,
    code: &'a str,
) -> impl Iterator<Item = (Range<usize>, Attribute)> + 'a {
    debug_assert_eq!(src.len(), code.len());
    let mut next = 0;
    code.match_indices('#').filter_map(move |(start, _)| {
        if start < next {
            return None;
        }
        let tail = code[start + 1..].trim_start();
        let tail = tail.strip_prefix('!').unwrap_or(tail).trim_start();
        if !tail.starts_with('[') {
            return None;
        }
        next = end(code, code.len() - tail.len());
        let attr = Attribute::parse_outer
            .parse_str(&src[start..next])
            .ok()?
            .pop()?;
        Some((start..next, attr))
    })
}

pub fn test_items(src: &str, s: &str) -> Vec<Range<usize>> {
    let mut spans = vec![];
    let mut pos = 0;
    for (range, attr) in attributes(src, s) {
        let test = matches!(&attr.meta, Meta::Path(p) if p.is_ident("test"));
        if range.start < pos || !(test || test_only(&attr)) {
            continue;
        }
        let Some(open) = s[range.end..].find(['{', '}', ';']) else {
            continue;
        };
        let mut a = range.start;
        let mut b = end(s, range.end + open);
        // A cfg can also decorate a field, match arm or array element. The
        // next brace/semicolon may belong to unrelated production tokens.
        // Only remove a complete item or statement; keep ambiguous fragments.
        // Property-test macros accept non-Rust parameters (`x in ...`).
        // Require the entire balanced parameter list followed by the body.
        let header = &s[range.end..=range.end + open];
        let test_fn = test
            && re!(r"^\s*fn\s+(?:r#)?\w+\s*\(")
                .find(header)
                .is_some_and(|f| header[end(header, f.end() - 1)..].trim() == "{");
        if !test_fn && syn::parse_str::<syn::Stmt>(&src[a..b]).is_err() {
            if !s[b..].starts_with(';') || syn::parse_str::<syn::Stmt>(&src[a..=b]).is_err() {
                continue;
            }
            b += 1;
        }
        let line_start = src[..a].rfind('\n').map_or(0, |i| i + 1);
        let line_end = src[b..].find('\n').map_or(src.len(), |i| b + i + 1);
        if line_start >= pos
            && src[line_start..a].trim().is_empty()
            && src[b..line_end].trim().is_empty()
        {
            a = line_start;
            b = line_end;
        }
        spans.push(a..b);
        pos = b;
    }
    spans
}
fn project(src: &str, keep_literals: bool) -> String {
    let code = masked(src, None);
    let spans = test_items(src, &code);
    let mut out = if keep_literals { src.to_owned() } else { code };
    for span in spans.into_iter().rev() {
        // Retain a token separator unless removing a whole line. Raw and
        // masked projections must agree on offsets for syntax consumers.
        let separator = if src[span.clone()].ends_with('\n') {
            ""
        } else {
            " "
        };
        out.replace_range(span, separator);
    }
    out
}
pub fn live_source(src: &str) -> String {
    project(src, true)
}
pub fn without_tests(src: &str) -> String {
    project(src, false)
}
pub fn compact(s: &str) -> String {
    s.split_whitespace().collect()
}
pub fn functions(s: &str) -> impl Iterator<Item = (&str, usize, &str)> {
    re!(r"\bfn\s+(\w+)\s*(?:<[^;{}]*?>\s*)?\([^;{}]*?\)[^;{}]*\{")
        .captures_iter(s)
        .map(|c| {
            let m = c.get(0).unwrap();
            (
                c.get(1).unwrap().as_str(),
                m.start(),
                &s[m.start()..end(s, m.end() - 1)],
            )
        })
}
// Flatten grouped imports, so a sibling hidden inside `use crate::{...}` is still checked.
pub fn use_names(item: &syn::ItemUse) -> Vec<(String, String)> {
    bindings(item)
        .into_iter()
        .map(|(alias, path, _)| (alias, path))
        .collect()
}
fn bindings(item: &syn::ItemUse) -> Vec<(String, String, bool)> {
    use syn::UseTree;
    fn expand(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<(String, String, bool)>) {
        let (name, alias) = match tree {
            UseTree::Path(p) => {
                prefix.push(p.ident.unraw().to_string());
                expand(&p.tree, prefix, out);
                prefix.pop();
                return;
            }
            UseTree::Group(g) => {
                for item in &g.items {
                    expand(item, prefix, out);
                }
                return;
            }
            UseTree::Name(n) => (n.ident.unraw().to_string(), None),
            UseTree::Rename(r) => (
                r.ident.unraw().to_string(),
                Some(r.rename.unraw().to_string()),
            ),
            UseTree::Glob(_) => ("*".into(), None),
        };
        let mut path = prefix.clone();
        if name != "self" {
            path.push(name);
        }
        let renamed = alias.is_some();
        if let Some(alias) = alias.or_else(|| path.last().cloned()) {
            out.push((alias, path.join("::"), renamed));
        }
    }
    let mut out = vec![];
    expand(&item.tree, &mut vec![], &mut out);
    out
}

pub(crate) fn check_include_imports(item: &syn::ItemUse) -> Result<()> {
    let exported = !matches!(item.vis, syn::Visibility::Inherited);
    for (alias, path, renamed) in bindings(item) {
        let builtin = matches!(
            path.rsplit("::").next(),
            Some("include" | "include_str" | "include_bytes")
        );
        let mut parts = path.split("::");
        let implicit = matches!(parts.next(), Some("std" | "core"))
            && matches!(parts.next(), Some("*" | "prelude"));
        ensure!(
            !(implicit || builtin && (renamed || exported)),
            "forbidden include import: {path} as {alias}"
        );
    }
    Ok(())
}
pub fn imports(code: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    for (start, _, word) in tokens(code) {
        if word == "use"
            && let Some(end) = code[start..].find(';')
            && let Ok(item) = syn::parse_str::<syn::ItemUse>(&code[start..=start + end])
        {
            out.extend(use_names(&item));
        }
    }
    out
}

pub fn function<'a>(src: &'a str, name: &str) -> Result<&'a str> {
    functions(src)
        .find(|x| x.0 == name)
        .map(|x| x.2)
        .with_context(|| format!("missing function {name}"))
}
pub fn require(s: &str, label: &str, list: &[&str]) -> Result<()> {
    let c = compact(s);
    for needle in list {
        ensure!(c.contains(needle), "{label}: missing {needle}");
    }
    Ok(())
}

#[test]
fn test_macro_parameters_are_delimited_tokens() {
    let raw = r#"properties! { #[test] fn probe(x in range(1, 5)) { consume("Test"); } } const LIVE:&str="Live";"#;
    let live = live_source(raw);
    assert!(!live.contains("Test"));
    assert!(live.contains("\"Live\""));
}

#[test]
fn projected_tokens_keep_comments_and_literal_contents() {
    let prefix = "const A:&str=\"#[test] fn fake() {}\"; /* before\n*/";
    let suffix = "/* after\n// */ const B:&str=r#\"/* literal */\"#;";
    let raw = format!("{prefix}#[cfg(test)] mod cut {{ /* }} */ }}{suffix}");
    let live = live_source(&raw);
    assert_eq!(live, format!("{prefix} {suffix}"));
    assert_eq!(without_tests(&raw), masked(&live, None));
    syn::parse_file(&live).unwrap();
}

#[test]
fn c_literals_and_raw_delimiters() {
    for literal in [
        r#"c"escaped \" world.query() RenderLayers::layer(1)""#,
        r##"cr#" " /* */ "#"##,
        r###"cr##"a"#b"##"###,
    ] {
        assert!(masked(literal, None).trim().is_empty(), "{literal}");
        assert!(masked(&format!("{literal} live"), None).ends_with(" live"));
    }
}

/// Literal file edges, including nested macros and doc attributes. Unresolved
/// operands stay explicit: consumers may not assume the file is unused.
pub fn includes<'a>(path: &str, src: &'a str) -> Vec<(&'a str, Option<String>)> {
    if !src.contains("include") {
        return vec![];
    }
    let words: Vec<_> = tokens(src)
        .filter(|(_, k, _)| !matches!(k, K::LineComment | K::BlockComment { .. } | K::Whitespace))
        .map(|(_, _, s)| s)
        .collect();
    let mut edges = vec![];
    let mut quoted = vec![];
    for (i, &word) in words.iter().enumerate() {
        let name = word.trim_start_matches("r#");
        match name {
            "(" | "[" | "{" => {
                quoted.push(quoted.last() == Some(&true) || words[..i].ends_with(&["quote", "!"]))
            }
            ")" | "]" | "}" => {
                quoted.pop();
            }
            "include" | "include_str" | "include_bytes" if words.get(i + 1) == Some(&"!") => {
                let target = match &words[i + 2..] {
                    ["(" | "[" | "{", lit, ")" | "]" | "}", ..]
                    | ["(" | "[" | "{", lit, ",", ")" | "]" | "}", ..] => {
                        syn::parse_str::<syn::LitStr>(lit).ok().map(|s| s.value())
                    }
                    // Emitted by a procedural macro for its caller, not read here.
                    _ if quoted.last() == Some(&true) => continue,
                    _ => None,
                };
                let resolved = target
                    .filter(|p| !p.starts_with('/') && !p.contains(['\\', ':']))
                    .map(|p| {
                        let dir = path.rsplit_once('/').map_or("", |x| x.0);
                        crate::guards::normalize(&format!("{dir}/{p}"))
                    });
                edges.push((name, resolved));
            }
            _ => {}
        }
    }
    edges
}
