#![cfg(feature = "build")]
#![forbid(unsafe_code)]
use pipit_quickjs::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
};

struct Tree(PathBuf);
impl Tree {
    fn new(source: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pjs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let tree = Self(dir);
        tree.write("main.js", source);
        tree
    }
    fn write(&self, name: &str, source: &str) {
        fs::write(self.0.join(name), source).unwrap();
    }
    fn build(&self) -> Result<Bundle, JsError> {
        build_bundle(&self.0, "main.js", &BuildOptions::default())
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn probe_reads_actual_compiled_requests_and_never_runs_code() {
    let tree = Tree::new(
        r#"// import 'file:bad'
        export { x } from /* split */ './a\x2ejs';
        const decoy = "import './missing.js'";
        throw new Error('build must not run this');"#,
    );
    tree.write("a.js", "import './main.js';\r\nexport const x=42;\r");
    let bundle = tree.build().unwrap();
    let records = &bundle.manifest().modules;
    assert_eq!(records.len(), 2);
    assert!(records["main.js"].dependencies.contains("./a.js"));
    assert_eq!(
        records["a.js"].source,
        "import './main.js';\nexport const x=42;\n"
    );
    let bytes = bundle.to_bytes();
    assert_eq!(tree.build().unwrap().to_bytes(), bytes);
    assert_eq!(Bundle::from_bytes(&bytes).unwrap(), bundle);
    for i in 0..bytes.len() {
        let mut corrupt = bytes.clone();
        corrupt[i] ^= 1;
        assert!(Bundle::from_bytes(&corrupt).is_err());
    }
}

#[test]
fn build_errors_are_attributed_and_external_names_require_grants() {
    let tree = Tree::new("import './missing.js'");
    assert_eq!(
        tree.build(),
        Err(JsError::MissingModule("missing.js".into()))
    );
    tree.write("missing.js", "export const = ;");
    assert!(matches!(tree.build(), Err(JsError::Syntax { module, .. }) if module == "missing.js"));
    for name in [
        "../../etc/passwd",
        "./../escape",
        "file:world",
        "./%2e%2e/secret",
        "pipit:core",
        "https://example.org",
    ] {
        tree.write("main.js", &format!("import '{name}';"));
        assert!(
            matches!(tree.build(), Err(JsError::ForbiddenImport(_))),
            "{name}"
        );
    }
    tree.write("main.js", "import 'pipit:core';");
    let mut options = BuildOptions::default();
    options.external_modules.insert("pipit:core".into());
    assert!(
        BundleBuilder::new(&tree.0, options.clone())
            .build("./main.js")
            .is_ok()
    );
    options.max_source_bytes = 3;
    assert!(build_bundle(&tree.0, "main.js", &options).is_err());
}

#[cfg(unix)]
#[test]
fn links_cannot_escape_root() {
    let outside = Tree::new("export const secret=1;");
    let tree = Tree::new("import './link.js'");
    std::os::unix::fs::symlink(outside.0.join("main.js"), tree.0.join("link.js")).unwrap();
    assert!(matches!(tree.build(), Err(JsError::ForbiddenImport(_))));
}

#[test]
fn classic_images_are_real_and_deterministic() {
    let compile = || compile_script_image(b"globalThis.count = 42;", "start.js").unwrap();
    assert!(!compile().is_empty());
    assert_eq!(compile(), compile());
    assert!(compile_script_image(b"let = ;", "start.js").is_err());
}

#[cfg(feature = "runtime")]
#[test]
fn bounded_static_chain_and_repeated_evaluation() {
    let tree = Tree::new("export {tick} from './1.js';");
    for i in 1..63 {
        tree.write(
            &format!("{i}.js"),
            &format!("export {{tick}} from './{}.js';", i + 1),
        );
    }
    tree.write("63.js", "export const tick = () => 42;");
    let bundle = tree.build().unwrap();
    let mut vm = JsRuntime::new(Default::default()).unwrap();
    vm.load_bundle(&bundle).unwrap();
    assert_eq!(
        vm.call_export(bundle.entry(), "tick", &[]),
        Ok(Value::Int(42))
    );
    tree.write("63.js", "import './64.js';");
    assert!(matches!(tree.build(), Err(JsError::InvalidBundle(_))));
}

#[cfg(feature = "runtime")]
#[test]
fn deterministic_build_load_call_and_live_exports() {
    let tree = Tree::new("export {tick} from './math.js';");
    tree.write("math.js", "let n=1; export const tick=()=>++n;");
    let bytes = tree.build().unwrap().to_bytes();
    assert_eq!(bytes, tree.build().unwrap().to_bytes());
    let mut forged = bytes.clone();
    let offset = forged.len() - 32;
    forged[offset..].fill(0);
    let unchecked = Bundle::from_bytes_with(&forged, |_| [0; 32]).unwrap();
    let bundle = Bundle::from_bytes(&bytes).unwrap();
    let mut vm = JsRuntime::new(Default::default()).unwrap();
    assert!(matches!(
        vm.load_bundle(&unchecked),
        Err(JsError::InvalidBundle(_))
    ));
    vm.load_bundle(&bundle).unwrap();
    for expected in [2, 3] {
        vm.eval_module(bundle.entry()).unwrap();
        assert_eq!(
            vm.call_export(bundle.entry(), "tick", &[]).unwrap(),
            Value::Int(expected)
        );
    }
}
