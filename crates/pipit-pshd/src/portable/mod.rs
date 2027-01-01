//! Portable binding ABI and normalization of a private SPIR-V 1.3 copy.
//! Accepts a narrow, validated Slang subset, not arbitrary SPIR-V. Validate
//! the original and the returned module before using either with a driver.
mod instructions;
mod mapping;
mod samplers;
mod storage;
#[cfg(test)]
mod tests;

pub use mapping::{SEPARATE_SAMPLER_BASE, Slot, locations};
pub use storage::{ImageFormat, StorageImage};

use crate::{Kind, Layout, MAX_BYTES};
use instructions::{Inst, Module, emit};
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct Unsupported(String);

impl Unsupported {
    fn new(reason: &str) -> Self {
        Self(reason.to_owned())
    }
}
impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Unsupported SPIR-V: {}", self.0)
    }
}
impl std::error::Error for Unsupported {}
type Result<T> = std::result::Result<T, Unsupported>;

#[derive(Debug)]
pub struct Portable {
    pub spirv: Vec<u8>,
    pub storage: BTreeMap<Slot, StorageImage>,
}

#[derive(Default)]
struct Decorations {
    group: Option<u32>,
    binding: Option<u32>,
    non_readable: bool,
}

fn descriptors(module: &Module<'_>) -> Result<BTreeMap<Slot, (u32, bool)>> {
    let mut decorations = BTreeMap::<u32, Decorations>::new();
    for &i in &module.ops {
        if i.op != 71 {
            continue;
        }
        let d = decorations.entry(i.a[0]).or_default();
        let duplicate = match i.a {
            [_, 33, value] => d.binding.replace(*value).is_some(),
            [_, 34, value] => d.group.replace(*value).is_some(),
            [_, 25] => std::mem::replace(&mut d.non_readable, true),
            [_, 33 | 34 | 25, ..] => return Err(i.error("invalid decoration")),
            _ => false,
        };
        if duplicate {
            return Err(i.error("duplicate decoration"));
        }
    }
    let mut slots = BTreeMap::new();
    for (&id, &i) in &module.defs {
        let d = decorations.remove(&id).unwrap_or_default();
        let resource = i.op == 59 && matches!(i.a[2], 0 | 2 | 12);
        match (resource, d.group, d.binding) {
            (true, Some(group), Some(binding)) => {
                if slots
                    .insert(Slot { group, binding }, (id, d.non_readable))
                    .is_some()
                {
                    return Err(i.error("duplicate binding"));
                }
            }
            (false, None, None) => (),
            _ => return Err(i.error("missing or unexpected resource binding")),
        }
    }
    Ok(slots)
}

struct Resource {
    slot: Slot,
    ty: u32,
    sampler: Option<Slot>,
    non_readable: bool,
}

fn resources(module: &Module<'_>, layout: &Layout) -> Result<BTreeMap<u32, Resource>> {
    let mut slots = descriptors(module)?;
    let mut resources = BTreeMap::new();
    for (b, slot, sampler) in locations(layout) {
        let (id, non_readable) = slots
            .remove(&slot)
            .ok_or_else(|| Unsupported(format!("missing {slot:?}")))?;
        let var = module.defs[&id];
        let ptr = module.defs[&var.a[0]];
        if ptr.op != 32 || ptr.a[1] != var.a[2] || var.a.len() != 3 {
            return Err(var.error("invalid descriptor pointer"));
        }
        let ty = ptr.a[2];
        let base = module.defs[&ty];
        let valid = match b.kind {
            Kind::Sampler => base.op == 27 && var.a[2] == 0,
            Kind::ReadTexture | Kind::WriteTexture => base.op == 25 && var.a[2] == 0,
            _ => base.op == 30 && var.a[2] != 0,
        };
        if !valid {
            return Err(var.error("descriptor array or unexpected resource type"));
        }
        if var.a[2] != 0 {
            continue;
        }
        let image = if sampler.is_some() {
            module.defs[&base.a[1]]
        } else {
            base
        };
        let storage = b.kind == Kind::WriteTexture;
        if image.op != 25
            || image.a[2] != 1
            || image.a[3] == 1
            || image.a[4..6] != [0, 0]
            || image.a[6] != if storage { 2 } else { 1 }
        {
            return Err(image.error("expected non-arrayed 2D image"));
        }
        if storage || sampler.is_some() {
            resources.insert(
                id,
                Resource {
                    slot,
                    ty,
                    sampler,
                    non_readable,
                },
            );
        }
    }
    if !slots.is_empty() {
        return Err(Unsupported::new("extra descriptor"));
    }
    Ok(resources)
}

#[derive(Default)]
struct Edits {
    decorations: Vec<u32>,
    types: Vec<u32>,
    variables: Vec<u32>,
    replacements: BTreeMap<usize, Vec<u32>>,
}

impl Edits {
    fn finish(self, module: &Module<'_>) -> Vec<u8> {
        let mut out = module.header.to_vec();
        let mut declarations = self.decorations;
        let mut globals = Vec::new();
        let mut functions = Vec::new();
        let mut in_functions = false;
        for &inst in &module.ops {
            in_functions |= inst.op == 54;
            let dst = if in_functions {
                &mut functions
            } else if inst.op == 59 {
                &mut globals
            } else if matches!(inst.op, 1 | 19..=33 | 41..=46) {
                &mut declarations
            } else {
                &mut out
            };
            if let Some(words) = self.replacements.get(&inst.at) {
                dst.extend(words);
            } else {
                emit(dst, inst.op, inst.a);
            }
        }
        // Annotations must precede all types; re-used pointer declarations
        // can occur after the original combined variable in Slang output.
        out.extend(declarations);
        out.extend(self.types);
        out.extend(globals);
        out.extend(self.variables);
        out.extend(functions);
        out.into_iter().flat_map(u32::to_le_bytes).collect()
    }
}

/// Reject any use outside the proven subset, including escapes through calls,
/// copies and control flow. The package payload itself is never modified.
pub fn normalize(spirv: &[u8], layout: &Layout) -> Result<Portable> {
    if !spirv.len().is_multiple_of(4) || spirv.len() > MAX_BYTES {
        return Err(Unsupported::new("invalid byte length"));
    }
    let words: Vec<_> = spirv
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect();
    let mut module = Module::parse(&words)?;
    let entry = module
        .ops
        .iter()
        .find(|i| i.op == 15)
        .ok_or_else(|| Unsupported::new("no entry point"))?;
    let model = match layout.stage() {
        crate::Stage::Vertex => 0,
        crate::Stage::Fragment => 4,
        crate::Stage::Compute => 5,
    };
    if entry.a[0] != model {
        return Err(entry.error("entry stage does not match layout"));
    }
    let resources = resources(&module, layout)?;
    let mut edits = Edits::default();
    let mut storage = BTreeMap::new();
    let mut types = samplers::Types::default();
    for (id, resource) in resources {
        let loads = loads(&module, id, resource.ty)?;
        if let Some(sampler) = resource.sampler {
            types.split(&mut module, &mut edits, id, sampler, &loads)?;
        } else {
            let image = storage::analyze(&module, &mut edits, id, &resource, &loads)?;
            storage.insert(resource.slot, image);
        }
    }
    Ok(Portable {
        spirv: edits.finish(&module),
        storage,
    })
}

fn loads<'a>(module: &Module<'a>, id: u32, ty: u32) -> Result<BTreeMap<u32, Inst<'a>>> {
    let mut loads = BTreeMap::new();
    for &i in &module.ops {
        for (index, value) in i.uses().filter(|&(_, v)| v == id) {
            match (i.op, index) {
                (5 | 71, 0) => (),
                (61, 2) if i.a[0] == ty && i.block != 0 => {
                    loads.insert(i.a[1], i);
                }
                _ => return Err(i.error(&format!("unexpected use of descriptor %{value}"))),
            }
        }
    }
    if loads.is_empty() {
        return Err(module.defs[&id].error("unused descriptor"));
    }
    Ok(loads)
}
