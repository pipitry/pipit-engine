use crate::*;
pub mod duplication;
mod modules;
pub use modules::ownership;
pub(crate) use modules::package_modules;
pub fn normalize(s: &str) -> String {
    let mut out = vec![];
    for part in s.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_none_or(|p| *p == "..") {
                    out.push("..");
                } else {
                    out.pop();
                }
            }
            p => out.push(p),
        }
    }
    out.join("/")
}
pub struct Production {
    pub fixtures: BTreeSet<String>,
    pub code: Files,
}
impl Production {
    pub fn new(files: &Files, roots: &arch::TargetRoots) -> Self {
        let duplication::Classification {
            fixtures,
            reachable,
        } = duplication::classify(files, roots, &roots.additional);
        let code = files
            .iter()
            .filter(|(p, _)| reachable.contains(*p) || source::production(p, &fixtures))
            .map(|(p, s)| (p.clone(), source::without_tests(s)))
            .collect();
        Self { fixtures, code }
    }
}
#[cfg(test)]
pub(crate) fn code(files: &Files) -> Files {
    Production::new(files, &Default::default()).code
}
pub fn base() -> String {
    std::env::var("PIPIT_BASE_SHA").unwrap_or_else(|_| "origin/main".into())
}
pub fn previous(path: &str) -> Result<Option<String>> {
    let mut base = base();
    if repo::git(&["rev-parse", "--verify", "-q", &format!("{base}^{{commit}}")]).is_err() {
        ensure!(
            std::env::var_os("PIPIT_BASE_SHA").is_none(),
            "missing PR base"
        );
        base = "HEAD".into();
    }
    // Follow a policy moved from another directory without resetting the budget.
    let tree = repo::git(&["ls-tree", "-r", "--name-only", &base])?;
    let name = path.rsplit('/').next().unwrap();
    let Some(path) = tree.lines().find(|p| p.rsplit('/').next() == Some(name)) else {
        return Ok(None);
    };
    Ok(Some(repo::git(&["show", &format!("{base}:{path}")])?))
}
pub fn sizes(src: &Files) -> BTreeMap<String, usize> {
    let mut sizes = BTreeMap::new();
    for (path, s) in src {
        if s.lines().count() > 600 {
            sizes.insert(path.clone(), s.lines().count());
        }
        let mut scopes = vec![];
        let mut counts = BTreeMap::new();
        for c in re!(r"\b(?:(fn|mod|trait)\s+(\w+)|impl\b([^;{}]*))[^;{}]*([;{])").captures_iter(s)
        {
            if &c[4] == ";" {
                continue;
            }
            let m = c.get(0).unwrap();
            let end = source::end(s, m.end() - 1);
            while scopes.last().is_some_and(|(e, _)| *e <= m.start()) {
                scopes.pop();
            }
            let label = c
                .get(2)
                .or(c.get(3))
                .unwrap()
                .as_str()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if c.get(1).is_some_and(|x| x.as_str() == "fn") {
                let mut key = path.clone();
                for (_, parent) in &scopes {
                    key += &format!("::{parent}");
                }
                key += &format!("::{label}");
                let n = counts.entry(key.clone()).or_insert(0);
                *n += 1;
                if *n > 1 {
                    key += &format!("#{n}");
                }
                let len = s[m.start()..end].lines().count();
                if len > 140 {
                    sizes.insert(key, len);
                }
            }
            scopes.push((end, label));
        }
    }
    sizes
}
pub fn exemptions(src: &str) -> usize {
    re!(r"\bclippy\s*::\s*(?:too_many_arguments|type_complexity)\b")
        .find_iter(src)
        .count()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budgets() {
        let sample = format!(
            "#[test] fn big(){{{}}}\nfn f(){{\n{}}}",
            "x\n".repeat(701),
            "x;\n".repeat(139)
        );
        assert_eq!(
            sizes(&code(&Files::from([("src/f.rs".into(), sample)])))["src/f.rs::f"],
            141
        );
        assert_eq!(
            exemptions(concat!(
                "clippy :: ",
                "type_complexity, clippy::too_many_arguments_extra"
            )),
            1
        );
    }
}
#[test]
fn line_thresholds_and_distinct_scopes() {
    let path = "src/draw.rs";
    let check = |s: String| sizes(&code(&Files::from([(path.into(), s)])));
    let draw = |n: usize| format!("fn draw() {{\n{}}}\n", "frame();\n".repeat(n - 2));
    assert!(check(draw(140)).is_empty());
    assert!(check("x\n".repeat(600)).is_empty());
    assert_eq!(check("x\n".repeat(601))[path], 601);
    let cap = check(draw(141));
    assert_eq!(cap["src/draw.rs::draw"], 141);
    assert_eq!(cap, check(format!("#[test]\n{}{}", draw(800), draw(141))));
    assert_eq!(
        cap,
        check(draw(141).replace("frame();", r##"frame(r#"}"#); /* } */"##))
    );
    let pair = check(format!(
        "impl A {{ {} }} impl B {{ {} }}",
        draw(151),
        draw(141)
    ));
    assert_eq!(pair["src/draw.rs::A::draw"], 151);
    assert_eq!(pair["src/draw.rs::B::draw"], 141);
    assert!(
        sizes(&code(&Files::from([(
            "crates/example/tests/sample.rs".into(),
            draw(800)
        )])))
        .is_empty()
    );
    let fixture = "#[expect(clippy::args, clippy::complex)] #[allow(clippy::args)] #[cfg_attr(test, expect(clippy :: complex))] #[allow(clippy::args_extra)]".replace("args","too_many_arguments").replace("complex","type_complexity");
    assert_eq!(exemptions(&fixture), 4);
    assert_eq!(exemptions("fn ordinary(){}"), 0);
}
