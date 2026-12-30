//! Compile a directory, verify its bytes and invoke the entry module.
#![forbid(unsafe_code)]
use pipit_quickjs::{BuildOptions, Bundle, JsRuntime, Value, build_bundle};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/scripts");
    let built = build_bundle(dir, "main.mjs", &BuildOptions::default())?;
    let bundle = Bundle::from_bytes(&built.to_bytes())?;
    let mut vm = JsRuntime::new(Default::default())?;
    vm.load_bundle(&bundle)?;
    vm.eval_module(bundle.entry())?;
    let answer = vm.call_export(bundle.entry(), "tick", &[Value::Int(21)])?;
    println!("{answer:?}");
    Ok(())
}
