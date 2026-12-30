//! Preserve the L1 fingerprint wire format across the migration. Each independent
//! domain ratchets instance counts AND the union of physical lines. Zero waivers.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
const KEYWORDS: &str = "as async await break const continue crate dyn else enum extern fn for gen if impl in let loop macro_rules match mod move mut pub ref return self Self static struct super trait type union unsafe use where while yield _";
#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Budget {
    covered: usize,
    waivers: BTreeMap<String, usize>,
    windows: BTreeMap<String, usize>,
}
type Budgets = BTreeMap<String, Budget>;
#[derive(Clone)]
struct Site<'a> {
    path: &'a str,
    start: usize,
    end: usize,
    lines: Vec<usize>,
}
type Group<'a> = HashMap<String, Vec<Site<'a>>>;

pub fn fixtures(files: &Files, roots: &arch::TargetRoots) -> BTreeSet<String> {
    fixtures_in(files, roots, &roots.additional)
}

/// `snapshot` can supply intermediate modules outside the caller's input
/// domain. Never consult the filesystem: in hook mode both views are frozen.
pub fn fixtures_in(files: &Files, roots: &arch::TargetRoots, snapshot: &Files) -> BTreeSet<String> {
    classify(files, roots, snapshot).fixtures
}

#[derive(Default)]
pub(super) struct Classification {
    pub fixtures: BTreeSet<String>,
    pub reachable: BTreeSet<String>,
}

pub(super) fn classify(
    files: &Files,
    roots: &arch::TargetRoots,
    snapshot: &Files,
) -> Classification {
    let mut result = Classification {
        reachable: roots.paths.clone(),
        ..Default::default()
    };
    let mut uncertain = false;
    type Node<'a> = (&'a str, bool); // physical file and sibling vs stem layout
    let lookup = |path: &str| {
        files
            .get_key_value(path)
            .or_else(|| snapshot.get_key_value(path))
    };
    let mut pending = vec![];
    for root in &roots.paths {
        let Some((path, _)) = lookup(root) else {
            uncertain = true;
            continue;
        };
        pending.push((path.as_str(), true));
    }
    let mut parents: BTreeMap<Node, Vec<(Node, bool)>> = BTreeMap::new();
    let mut seen = BTreeSet::<Node>::new();
    let mut missing = BTreeSet::new();
    // Start at Cargo roots so a #[path] module isn't also guessed to have a
    // stem layout. Still inspect loose sources for incoming production edges.
    for loose in [false, true] {
        if loose {
            // Count names normally reserved for test suites only when Cargo
            // reaches them. The second pass must not invent production roots.
            result
                .reachable
                .extend(seen.iter().map(|&(path, _)| path.to_owned()));
            pending.extend(
                files
                    .keys()
                    .filter(|p| {
                        source::loose_candidate(p) && !result.reachable.contains(p.as_str())
                    })
                    .map(|p| (p.as_str(), p.ends_with("/mod.rs"))),
            );
        }
        while let Some(node @ (path, sibling)) = pending.pop() {
            if !seen.insert(node) {
                continue;
            }
            let (_, src) = lookup(path).unwrap();
            if !files.contains_key(path) && syn::parse_file(src).is_err() {
                uncertain = true;
                continue;
            }
            if !src.contains("mod") && !src.contains("include") {
                continue;
            }
            let Some(edges) = modules::declarations(path, src, sibling) else {
                uncertain = true;
                continue;
            };
            for edge in edges {
                let mut found = false;
                for candidate in edge.candidates {
                    if let Some((file, _)) = lookup(&candidate) {
                        let child = (
                            file.as_str(),
                            edge.sibling_layout || file.ends_with("/mod.rs"),
                        );
                        parents.entry(child).or_default().push((node, edge.test));
                        pending.push(child);
                        found = true;
                    }
                }
                if !found && !edge.test && !loose {
                    missing.insert(node);
                }
            }
        }
    }
    // Grant only proved exemptions. An unproved cycle stays production, and
    // a missing production hop could hide an edge into *any* test file.
    let mut tests = BTreeSet::new();
    loop {
        let n = tests.len();
        for (&child, refs) in &parents {
            if !(child.1 && roots.paths.contains(child.0))
                && refs.iter().all(|(p, test)| *test || tests.contains(p))
            {
                tests.insert(child);
            }
        }
        if tests.len() == n {
            break;
        }
    }

    // Merely scanning a loose file is not an incoming production edge.
    let live: BTreeSet<_> = parents
        .keys()
        .filter(|n| !tests.contains(*n))
        .map(|n| n.0)
        .collect();
    result
        .reachable
        .retain(|p| roots.paths.contains(p) || live.contains(p.as_str()));
    if uncertain || !missing.is_subset(&tests) {
        return result;
    }
    result.fixtures = tests
        .into_iter()
        .filter(|n| !roots.paths.contains(n.0) && !live.contains(n.0))
        .map(|n| n.0.to_owned())
        .collect();
    result
}
fn item_end(code: &str) -> usize {
    if let Some(field) =
        re!(r"^\s*(?:#\s*\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:r#)?\w+\s*:").find(code)
        && !code[field.end()..].starts_with(':')
    {
        let mut depth = 0;
        for t in re!(r"->|[<>()\[\]{},]").find_iter(&code[field.end()..]) {
            match t.as_str() {
                "," if depth == 0 => return field.end() + t.end(),
                "}" if depth == 0 => return field.end() + t.start(),
                "<" | "(" | "[" | "{" => depth += 1,
                ">" | ")" | "]" | "}" => depth -= 1,
                _ => {}
            }
        }
    }
    code.find(['{', '}', ';']).map_or(code.len(), |i| {
        if code.as_bytes()[i] == b'}' {
            i
        } else {
            source::end(code, i)
        }
    })
}
fn split(src: &str, code: &str) -> [String; 2] {
    let (mut prod, mut tests, mut last) = (String::new(), String::new(), 0);
    for (range, attr) in source::attributes(src, code) {
        if range.start < last {
            continue;
        }
        let end = range.end + item_end(&code[range.end..]);
        let proof = attr.path().is_ident("cfg")
            && attr.parse_args::<syn::Meta>().is_ok_and(|pred| {
                pred == syn::parse_quote!(kani) || pred == syn::parse_quote!(any(test, kani))
            });
        if !proof && !source::test_only(&attr) {
            // L1 also counts opt-in test helpers, but never infer a module
            // exemption from an optional feature or a test function marker.
            let helper = attr.path().is_ident("test")
                || attr.meta == syn::parse_quote!(cfg(any(test, feature = "test-support")));
            if !helper || syn::parse_str::<syn::ItemMod>(&src[range.start..end]).is_ok() {
                continue;
            }
        }
        let item = &code[range.start..end];
        let prefix = &code[last..range.start];
        prod += prefix;
        prod += &newlines(item);
        tests += &newlines(prefix);
        if proof {
            tests += &newlines(item);
        } else {
            tests.push('\0');
            tests += item;
        }
        last = end;
    }
    prod += &code[last..];
    [prod, tests]
}
fn newlines(s: &str) -> String {
    "\n".repeat(line(s, s.len()) - 1)
}
fn scan<'a>(path: &'a str, s: &str, group: &mut Group<'a>) {
    let pattern = re!(
        r"#\s*\[\s*(?:derive|cfg)\s*\([^\]]*\)\s*\]|(?:\bpub(?:\s*\([^)]*\))?\s+)?\b(?:use\s+[^;]+|mod\s+\w+\s*);"
    );
    let s = pattern.replace_all(s, |c: &regex::Captures| newlines(&c[0]));
    let pattern = re!(
        r"\[\s*(?:-?(?:\d[\w.]*|true|false)\s*,\s*){4,}(?:-?(?:\d[\w.]*|true|false)\s*)?\]|(?:\(\s*(?:(?:\d[\w.]*|true|false)\s*,\s*){2,}[\w:]+\s*,?\s*\)\s*;\s*){3,}"
    );
    let s = pattern.replace_all(&s, |c: &regex::Captures| format!("\0{}", newlines(&c[0])));
    let mut tokens = vec![];
    let mut lines = vec![];
    let mut significant = BTreeSet::new();
    for (i, row) in s.lines().enumerate() {
        let pattern = re!(
            r"\b(?:0[xob][\da-fA-F_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?[\d_]+)?)(?:[iuf]\w+)?\b|r#\w+|\w+|::|->|=>|\.\.=|[.][.]|&&|\|\||<<|>>|[-+*/%&^|!<>=]=|\S"
        );
        for m in pattern.find_iter(row) {
            let t = m.as_str();
            if matches!(t, ")" | "]" | "}") && tokens.last() == Some(&",") {
                tokens.pop();
                lines.pop();
            }
            tokens.push(t);
            lines.push(i + 1);
            if t.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                significant.insert(i + 1);
            }
        }
    }
    let mut shape = tokens.clone();
    for (i, t) in tokens.iter().copied().enumerate() {
        if t.starts_with(|c: char| c.is_ascii_digit()) || matches!(t, "true" | "false") {
            shape[i] = "#lit";
        } else if t.starts_with(|c: char| c.is_lowercase() || c == '_')
            && !arch::listed(KEYWORDS, t)
            && !(i > 0 && matches!(tokens[i - 1], "." | "::"))
            && !matches!(tokens.get(i + 1), Some(&"::" | &"!"))
        {
            shape[i] = "$id";
        }
    }
    for (i, &t) in shape.iter().enumerate() {
        if i > 0 && !matches!(shape[i - 1], ";" | "{" | "}" | "=>" | "\0")
            || matches!(t, "}" | ")" | "]" | ";" | "," | "\0")
        {
            continue;
        }
        let row = &shape[i..shape.len().min(i + 56)];
        let stop = row
            .iter()
            .enumerate()
            .filter(|(_, t)| matches!(**t, ";" | "{" | "=>"))
            .nth(9);
        let row = if let Some((pos, _)) = stop {
            &row[..=pos]
        } else if row.len() < 56 {
            break;
        } else {
            row
        };
        if row.contains(&"\0") || row[1..].contains(&"fn") {
            continue;
        }
        if !row.iter().any(|&t| {
            matches!(
                t,
                "let"
                    | "if"
                    | "match"
                    | "for"
                    | "while"
                    | "loop"
                    | "return"
                    | "break"
                    | "continue"
                    | "="
                    | "+="
                    | "-="
                    | "*="
                    | "/="
                    | "|="
                    | "&="
                    | "^="
                    | "%="
            )
        }) && (row.contains(&"$")
            || !row.contains(&"(")
            || row.iter().filter(|&&s| s == ";").count() < 2 && !row.contains(&"."))
        {
            continue;
        }
        let mut ids = HashMap::new();
        let mut pattern = vec![];
        for (j, &v) in row.iter().enumerate() {
            if v == "$id" {
                let next = ids.len();
                pattern.push(ids.entry(tokens[i + j]).or_insert(next).to_string());
            }
        }
        let key = format!(
            "{}({}{})",
            row.join(" "),
            pattern.join(", "),
            if pattern.len() == 1 { "," } else { "" }
        );
        let end = i + row.len();
        let mut used = lines[i..end].to_vec();
        used.dedup();
        used.retain(|n| significant.contains(n));
        group.entry(key).or_default().push(Site {
            path,
            start: i,
            end,
            lines: used,
        });
    }
}
fn measure(group: Group) -> (Budget, BTreeMap<String, String>) {
    let mut locations = BTreeMap::new();
    let mut budget = Budget::default();
    let mut covered = BTreeSet::new();
    for (key, sites) in group {
        let (a, b) = (&sites[0], sites.last().unwrap());
        if a.path == b.path && b.start < a.end {
            continue;
        }
        let digest = blake2b_simd::Params::new()
            .hash_length(12)
            .hash(key.as_bytes())
            .to_hex()
            .to_string();
        budget.windows.insert(digest.clone(), sites.len());
        locations.insert(
            digest,
            sites
                .iter()
                .take(5)
                .map(|s| format!("{}:{}", s.path, s.lines.first().unwrap_or(&0)))
                .collect::<Vec<_>>()
                .join(", "),
        );
        for site in sites {
            for n in site.lines {
                covered.insert((site.path, n));
            }
        }
    }
    budget.covered = covered.len();
    (budget, locations)
}
fn bounded(current: &Budget, old: &Budget, sites: &BTreeMap<String, String>) -> Result<()> {
    for (digest, count) in &current.windows {
        ensure!(
            old.windows.get(digest) >= Some(count),
            "duplication {digest} x{count}: {:?}",
            sites.get(digest)
        );
    }
    ensure!(
        current.waivers.is_empty() && current.covered <= old.covered,
        "duplicate coverage {} > {} or new waiver",
        current.covered,
        old.covered
    );
    Ok(())
}
fn domains<'a>(files: &'a Files, roots: &arch::TargetRoots) -> Result<[Group<'a>; 2]> {
    let mut groups = [Group::new(), Group::new()];
    let classification = classify(files, roots, &roots.additional);
    for (path, src) in files
        .iter()
        .filter(|(p, _)| re!(r"^(src|crates|extensions|tests|examples)/.*\.rs$").is_match(p))
    {
        let code = source::masked(src, Some(b'0'));
        ensure!(
            !source::tokens(src).any(|(_, k, t)| k == rustc_lexer::TokenKind::LineComment
                && t[2..].trim_start().starts_with("dup-allow")),
            "{path}: no duplication waivers available"
        );
        if classification.reachable.contains(path)
            || source::loose_candidate(path) && !classification.fixtures.contains(path)
        {
            for (s, g) in split(src, &code).iter().zip(&mut groups) {
                scan(path, s, g);
            }
        } else if re!(r"(^|/)(tests|examples)/").is_match(path)
            || !re!(r"/(benches/|benchmark(/|\.rs$))").is_match(path)
        {
            scan(path, &code, &mut groups[1]);
        }
    }
    Ok(groups)
}
pub fn check(files: &Files, roots: &arch::TargetRoots, tighten: bool, policy: &str) -> Result<()> {
    let limits: Budgets = serde_json::from_str(&files[policy])?;
    let prev = previous(policy)?
        .map(|s| serde_json::from_str::<Budgets>(&s))
        .transpose()?;
    let groups = domains(files, roots)?;
    let mut measured = Budgets::new();
    for (domain, group) in ["production", "tests"].into_iter().zip(groups) {
        let (budget, sites) = measure(group);
        println!(
            "L1 {domain}: {} windows / {} lines",
            budget.windows.len(),
            budget.covered
        );
        let old = limits.get(domain).context("missing duplication budget")?;
        bounded(&budget, old, &sites)?;
        if let Some(prev) = &prev {
            bounded(
                old,
                prev.get(domain).context("missing previous domain")?,
                &sites,
            )?;
        }
        measured.insert(domain.into(), budget);
    }
    if limits != measured {
        ensure!(tighten, "lower budgets with just ratchet --tighten");
        fs::write(policy, serde_json::to_string_pretty(&measured)? + "\n")?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_renaming_and_counts() {
        let mut g = Group::new();
        let a = "let x = x + 1;\n".repeat(10);
        scan("a", &a, &mut g);
        assert_eq!(measure(g.clone()).0.covered, 0);
        scan("b", &a.replace('x', "other"), &mut g);
        let (b, sites) = measure(g);
        assert_eq!(b.covered, 20);
        assert!(bounded(&b, &Budget::default(), &sites).is_err());
        bounded(&b, &b, &sites).unwrap();
    }
    #[test]
    fn separate_proofs_and_tests() {
        let s = "#[cfg(test)] fn test(){} #[cfg(kani)] fn proof(){} fn live(){}";
        let [a, b] = split(s, s);
        assert!(
            a.contains("live") && !a.contains("test") && b.contains("test") && !b.contains("proof")
        );
    }
}

#[cfg(test)]
mod matrix_tests;
