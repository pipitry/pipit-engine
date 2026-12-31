//! Translation is deliberately downstream of the original SPIR-V reflection.
use crate::{Result, abi, run};
use naga::{
    back::wgsl,
    front::spv,
    valid::{Capabilities, ModuleInfo, ValidationFlags, Validator},
};
use pipit_pshd::{CROSS_ENTRY, Layout, portable};
use std::{fs, path::Path, process::Command};

fn validate(module: &naga::Module, target: &str) -> Result<ModuleInfo> {
    Validator::new(ValidationFlags::all(), Capabilities::default())
        .validate(module)
        .map_err(|e| format!("{target} validation: {e:?}").into())
}

pub fn compile(
    dir: &Path,
    spirv: &[u8],
    layout: &Layout,
    entry: &str,
    reflection: &[u8],
) -> Result<String> {
    let copy = portable::normalize(spirv, layout)?;
    let path = dir.join("portable.spv");
    fs::write(&path, &copy.spirv)?;
    run(Command::new("spirv-val")
        .args(["--target-env", "vulkan1.1"])
        .arg(path))?;
    let mut module = spv::parse_u8_slice(
        &copy.spirv,
        &spv::Options {
            adjust_coordinate_space: false,
            strict_capabilities: true,
            ..Default::default()
        },
    )
    .map_err(|e| format!("Naga SPIR-V import: {e:?}"))?;
    let [point] = module.entry_points.as_mut_slice() else {
        return Err("expected one SPIR-V entry".into());
    };
    if point.name != entry {
        return Err("SPIR-V logical entry mismatch".into());
    }
    point.name = CROSS_ENTRY.to_owned();
    let info = validate(&module, "SPIR-V")?;
    let original = abi::check(&module, layout, &copy)?;
    original.verify_locations(reflection)?;
    let text = wgsl::write_string(&module, &info, wgsl::WriterFlags::empty())?;
    let parsed = naga::front::wgsl::parse_str(&text).map_err(|e| e.emit_to_string(&text))?;
    validate(&parsed, "WGSL")?;
    let actual = abi::check(&parsed, layout, &copy)?;
    if original != actual {
        return Err(format!("WGSL interface mismatch: {original:?} vs {actual:?}").into());
    }
    Ok(text)
}
