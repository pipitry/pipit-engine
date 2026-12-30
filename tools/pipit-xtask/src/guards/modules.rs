use super::*;
use syn::{
    Attribute, Expr, Item, Lit, Meta, Token,
    ext::IdentExt,
    parse::{
        ParseStream, Parser,
        discouraged::{AnyDelimiter, Speculative},
    },
    punctuated::Punctuated,
};

#[derive(Default)]
struct ModulePaths {
    overrides: Vec<String>,
    explicit: bool,
}

impl ModulePaths {
    fn parse(attrs: &[Attribute]) -> Option<Self> {
        let mut paths = Self::default();
        for attr in attrs {
            paths.collect(&attr.meta, false)?;
        }
        Some(paths)
    }

    fn collect(&mut self, meta: &Meta, conditional: bool) -> Option<()> {
        let Some(name) = meta.path().get_ident() else {
            return Some(());
        };
        if name.unraw() == "cfg_attr" {
            let args = meta
                .require_list()
                .ok()?
                .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                .ok()?;
            // The first argument is a predicate, not an attribute. Consider
            // both branches rather than evaluating the current host's cfg.
            for attr in args.iter().skip(1) {
                self.collect(attr, true)?;
            }
        } else if name.unraw() == "path" {
            let Expr::Lit(lit) = &meta.require_name_value().ok()?.value else {
                return None;
            };
            let Lit::Str(lit) = &lit.lit else { return None };
            let path = lit.value();
            if path.starts_with('/') || path.contains(['\\', ':']) {
                return None;
            }
            self.overrides.push(path);
            self.explicit |= !conditional;
        }
        Some(())
    }

    // An override selects a directory on an inline module and a file on an
    // external module. Outside inline blocks it is relative to the source
    // file, not the stem used by the conventional layout.
    fn paths(&self, dirs: &[String], parent: Option<&str>, name: &str) -> BTreeSet<(String, bool)> {
        let mut paths = BTreeSet::new();
        for dir in dirs {
            for path in &self.overrides {
                paths.insert((
                    normalize(&format!("{}/{path}", parent.unwrap_or(dir))),
                    true,
                ));
            }
            if !self.explicit {
                paths.insert((normalize(&format!("{dir}/{name}")), false));
            }
        }
        paths
    }
}

pub(super) struct Declaration {
    // A default declaration selects either stem.rs or stem/mod.rs. Each
    // conditional override is a separate possibility, not another fallback.
    pub candidates: Vec<String>,
    pub sibling_layout: bool,
    pub test: bool,
}

pub(super) fn declarations(
    path: &str,
    src: &str,
    sibling_layout: bool,
) -> Option<Vec<Declaration>> {
    let mut edges = Vec::new();
    if src.contains("include") {
        for (kind, target) in source::includes(path, &source::live_source(src)) {
            if kind == "include" {
                edges.push(Declaration {
                    candidates: vec![target?],
                    sibling_layout: true,
                    test: false,
                });
            }
        }
    }
    edges.extend(modules(path, src, sibling_layout, None).ok()?);
    Some(edges)
}

fn modules(
    path: &str,
    src: &str,
    sibling_layout: bool,
    allowed: Option<&dyn Fn(&str) -> bool>,
) -> Result<Vec<Declaration>> {
    let file = syn::parse_file(src).context("cannot parse Rust source")?;
    if allowed.is_some() && src.contains("include") {
        (|input: ParseStream| Nested::scan_includes(input, false))
            .parse2(syn::parse_quote!(#file))?;
    }
    let parent = path.rsplit_once('/').map_or("", |p| p.0);
    let base = if sibling_layout || path.ends_with("/mod.rs") {
        parent
    } else {
        path.trim_end_matches(".rs")
    };
    let mut graph = Graph {
        allowed,
        edges: vec![],
    };
    graph.items(file.items, &[base.to_owned()], Some(parent), false)?;
    Ok(graph.edges)
}

struct Graph<'a> {
    allowed: Option<&'a dyn Fn(&str) -> bool>,
    edges: Vec<Declaration>,
}

impl Graph<'_> {
    fn items(
        &mut self,
        items: Vec<Item>,
        dirs: &[String],
        parent: Option<&str>,
        test: bool,
    ) -> Result<()> {
        for item in items {
            match item {
                Item::Mod(m) => {
                    let test = test || m.attrs.iter().any(source::test_only);
                    let paths = ModulePaths::parse(&m.attrs)
                        .context("external or unresolved module path")?
                        .paths(dirs, parent, &m.ident.unraw().to_string());
                    if let Some(allowed) = self.allowed {
                        for (p, explicit) in &paths {
                            ensure!(
                                !explicit || allowed(p),
                                "external or unresolved module path {p}"
                            );
                        }
                    }
                    if let Some((_, children)) = m.content {
                        let dirs: Vec<_> = paths.into_iter().map(|(dir, _)| dir).collect();
                        self.items(children, &dirs, None, test)?;
                    } else {
                        for (path, sibling_layout) in paths {
                            self.edges.push(Declaration {
                                candidates: if sibling_layout {
                                    vec![path]
                                } else {
                                    vec![format!("{path}.rs"), format!("{path}/mod.rs")]
                                },
                                sibling_layout,
                                test,
                            });
                        }
                    }
                }
                Item::Use(u) => {
                    if self.allowed.is_some() {
                        source::check_include_imports(&u)?;
                    }
                }
                other => {
                    let (tokens, in_macro) = match other {
                        Item::Macro(m) => (m.mac.tokens, true),
                        _ => (syn::parse_quote!(#other), false),
                    };
                    let mut nested = Nested::default();
                    (|input: ParseStream| nested.scan(input, in_macro)).parse2(tokens)?;
                    self.items(nested.items, dirs, parent, test)?;
                    for path in nested.paths {
                        ensure!(
                            !path.starts_with('/') && !path.contains(['\\', ':']),
                            "external or unresolved module path {path}"
                        );
                        for dir in dirs {
                            self.edges.push(Declaration {
                                candidates: vec![normalize(&format!(
                                    "{}/{path}",
                                    parent.unwrap_or(dir)
                                ))],
                                sibling_layout: true,
                                test,
                            });
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

// `syn/full` does not enable `syn/visit`. Descend through every delimited
// group of other items (including expressions, local blocks and macro input).
// Re-enter the item parser at the *start* of an attribute list; a successfully
// parsed inline module owns its entire body and is visited exactly once above.
#[derive(Default)]
struct Nested {
    items: Vec<Item>,
    paths: Vec<String>,
}

impl Nested {
    // Walk before `scan` can consume a whole mod/use (including its attributes)
    // and lose the surrounding macro context. Only direct calls have a file
    // operand that source::includes can validate without expanding the macro.
    fn scan_includes(input: ParseStream, in_macro: bool) -> syn::Result<()> {
        while !input.is_empty() {
            if input.peek(syn::Ident) {
                let name = input.parse::<syn::Ident>()?.unraw();
                if in_macro
                    && !input.peek(Token![!])
                    && matches!(
                        name.to_string().as_str(),
                        "include" | "include_str" | "include_bytes"
                    )
                {
                    return Err(syn::Error::new(
                        name.span(),
                        "forbidden include identifier inside macro",
                    ));
                }
                if !in_macro && input.peek(Token![!]) {
                    input.parse::<Token![!]>()?;
                    if name == "macro_rules" && input.peek(syn::Ident) {
                        input.parse::<syn::Ident>()?;
                    }
                    if input.cursor().any_group().is_some() {
                        Self::scan_includes(&input.parse_any_delimiter()?.2, true)?;
                    }
                }
            } else if input.cursor().any_group().is_some() {
                Self::scan_includes(&input.parse_any_delimiter()?.2, in_macro)?;
            } else {
                input.step(|c| Ok(((), c.token_tree().unwrap().1)))?;
            }
        }
        Ok(())
    }

    fn scan(&mut self, input: ParseStream, in_macro: bool) -> syn::Result<()> {
        while !input.is_empty() {
            if input.peek(Token![#])
                || input.peek(Token![pub])
                || input.peek(Token![unsafe])
                || input.peek(Token![mod])
                || input.peek(Token![use])
            {
                let fork = input.fork();
                if let Ok(m) = fork.parse::<syn::ItemMod>() {
                    input.advance_to(&fork);
                    self.items.push(Item::Mod(m));
                    continue;
                }
                let fork = input.fork();
                if let Ok(u) = fork.parse::<syn::ItemUse>() {
                    input.advance_to(&fork);
                    self.items.push(Item::Use(u));
                    continue;
                }
            }
            // A macro may accept a path separately from the module name.
            if in_macro
                && input.peek(syn::Ident)
                && input.peek2(Token![=])
                && input.fork().parse::<syn::Ident>()?.unraw() == "path"
                && input.peek3(syn::LitStr)
            {
                input.parse::<syn::Ident>()?;
                input.parse::<Token![=]>()?;
                self.paths.push(input.parse::<syn::LitStr>()?.value());
            } else if input.peek(Token![!]) {
                input.parse::<Token![!]>()?;
                if input.cursor().any_group().is_some() {
                    self.scan(&input.parse_any_delimiter()?.2, true)?;
                }
            } else if input.cursor().any_group().is_some() {
                self.scan(&input.parse_any_delimiter()?.2, in_macro)?;
            } else {
                input.step(|c| Ok(((), c.token_tree().unwrap().1)))?;
            }
        }
        Ok(())
    }
}

/// Check a source domain, independent of which features, test targets or
/// platforms Cargo would build today. Domain boundaries come from the caller.
pub fn ownership<'a>(
    files: &Files,
    packages: impl Iterator<Item = (&'a arch::Package, String)>,
    owns: impl Fn(&str) -> bool,
) -> Result<()> {
    let mut todo = Vec::new();
    let mut integration_roots = BTreeSet::new();
    for (package, dir) in packages {
        let base = package
            .manifest_path
            .parent()
            .context("missing manifest directory")?;
        for target in &package.targets {
            let rel = target.src_path.strip_prefix(base).with_context(|| {
                format!("{}: external target {:?}", package.name, target.src_path)
            })?;
            let rel = normalize(&rel.to_str().context("invalid target")?.replace('\\', "/"));
            let path = format!("{dir}/{rel}");
            ensure!(
                !rel.starts_with("../") && owns(&path) && files.contains_key(&path),
                "{}: external target {path}",
                package.name
            );
            if target.kind.iter().any(|kind| kind == "test") {
                integration_roots.insert(path.clone());
            }
            todo.push((path, true));
        }
    }
    let mut seen = BTreeSet::new();
    for loose in [false, true] {
        if loose {
            let reached: BTreeSet<_> = seen.iter().map(|(p, _)| p).collect();
            todo.extend(
                files
                    .keys()
                    .filter(|p| p.ends_with(".rs") && owns(p) && !reached.contains(p))
                    .map(|p| (p.clone(), p.ends_with("/mod.rs"))),
            );
        }
        while let Some(node) = todo.pop() {
            if !seen.insert(node.clone()) {
                continue;
            }
            let (path, sibling) = node;
            let src = &files[&path];
            for (kind, target) in source::includes(&path, src) {
                let target = target
                    .filter(|p| owns(p) && files.contains_key(p))
                    .with_context(|| format!("{path}: external or unresolved {kind}!"))?;
                if kind == "include" {
                    todo.push((target, true));
                }
            }
            let edges = modules(&path, src, sibling, Some(&owns)).with_context(|| path.clone())?;
            for edge in edges {
                for p in edge.candidates {
                    ensure!(
                        owns(&p)
                            && (!edge.sibling_layout || files.contains_key(&p))
                            && !(path.contains("/src/")
                                && !edge.test
                                && integration_roots.contains(&p)),
                        "{path}: external or unresolved module path {p}"
                    );
                    if files.contains_key(&p) && owns(&p) {
                        todo.push((p, edge.sibling_layout));
                    }
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn package_modules(
    path: &str,
    src: &str,
    dir: &str,
    packaged: &dyn Fn(&str) -> bool,
) -> Result<()> {
    let local = |p: &str| p.starts_with(dir);
    for edge in modules(path, src, true, Some(&local)).with_context(|| path.to_owned())? {
        if edge.sibling_layout {
            for p in edge.candidates {
                ensure!(packaged(&p), "{path}: external or unpackaged module {p}");
            }
        }
    }
    Ok(())
}
