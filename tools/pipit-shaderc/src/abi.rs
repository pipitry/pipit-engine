//! Compare both Naga modules to the independent PSHD layout and the proven
//! storage image metadata. Stage I/O is not encoded by PSHD: compare the
//! full interface on each side of the writer, without arena IDs or names.
use crate::Result;
use naga::{
    AddressSpace as Space, Binding, Handle, ImageClass, ImageDimension, Module, ShaderStage,
    StorageAccess as Access, StorageFormat, Type, TypeInner as Ty,
};
use pipit_pshd::{
    CROSS_ENTRY, Kind, Layout, Stage,
    portable::{ImageFormat, Portable, Slot, locations},
};
use std::collections::BTreeMap;

#[derive(Debug, Eq, PartialEq)]
enum Resource {
    Texture,
    Sampler,
    StorageImage(StorageFormat, Access),
    StorageBuffer(u32, Access),
    Uniform(u32),
}

fn expected(layout: &Layout, copy: &Portable) -> Result<BTreeMap<Slot, Resource>> {
    let mut map = BTreeMap::new();
    for (b, slot, separate) in locations(layout) {
        let resource = match b.kind {
            Kind::Sampler | Kind::ReadTexture => Resource::Texture,
            Kind::WriteTexture => {
                let image = copy
                    .storage
                    .get(&slot)
                    .ok_or("missing storage image metadata")?;
                let format = match image.format {
                    ImageFormat::Rgba8 => StorageFormat::Rgba8Unorm,
                    ImageFormat::R8 => StorageFormat::R8Unorm,
                };
                let access = if image.write_only {
                    Access::STORE
                } else {
                    Access::STORE | Access::LOAD
                };
                Resource::StorageImage(format, access)
            }
            Kind::ReadBuffer => Resource::StorageBuffer(b.bytes, Access::LOAD),
            Kind::WriteBuffer => Resource::StorageBuffer(b.bytes, Access::LOAD | Access::STORE),
            Kind::Uniform => Resource::Uniform(b.bytes),
        };
        if map.insert(slot, resource).is_some()
            || separate.is_some_and(|s| map.insert(s, Resource::Sampler).is_some())
        {
            return Err("portable binding collision".into());
        }
    }
    Ok(map)
}

fn resource(module: &Module, var: &naga::GlobalVariable) -> Result<Resource> {
    let ty = &module.types[var.ty].inner;
    match (var.space, ty) {
        (Space::Handle, Ty::Sampler { comparison: false }) => Ok(Resource::Sampler),
        (
            Space::Handle,
            Ty::Image {
                dim: ImageDimension::D2,
                arrayed: false,
                class,
            },
        ) => match *class {
            ImageClass::Sampled {
                kind: naga::ScalarKind::Float,
                multi: false,
            } => Ok(Resource::Texture),
            ImageClass::Storage { format, access } => Ok(Resource::StorageImage(format, access)),
            _ => Err("unsupported image class".into()),
        },
        (Space::Uniform, Ty::Struct { span, .. }) => Ok(Resource::Uniform(*span)),
        (Space::Storage { access }, Ty::Struct { members, .. }) => {
            if let [member] = members.as_slice()
                && member.offset == 0
                && let Ty::Array {
                    size: naga::ArraySize::Dynamic,
                    stride,
                    ..
                } = module.types[member.ty].inner
            {
                return Ok(Resource::StorageBuffer(stride, access));
            }
            Err("expected a single runtime array at offset zero".into())
        }
        _ => Err(format!("unsupported binding {:?} {ty:?}", var.space).into()),
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Interface {
    inputs: Vec<(Binding, Ty)>,
    outputs: Vec<(Binding, Ty)>,
}

impl Interface {
    /// SPIRV-Cross omits builtins and interpolation. Check its locations
    /// independently, then compare all bindings (including interpolation)
    /// and scalar/vector types across the two validated Naga modules.
    pub fn verify_locations(&self, reflection: &[u8]) -> Result<()> {
        let doc: serde_json::Value = serde_json::from_slice(reflection)?;
        for (key, fields) in [("inputs", &self.inputs), ("outputs", &self.outputs)] {
            let mut actual = fields
                .iter()
                .filter_map(|(binding, _)| match binding {
                    Binding::Location { location, .. } => Some(*location),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let mut expected = Vec::new();
            if let Some(array) = doc.get(key) {
                for item in array.as_array().ok_or("invalid stage interface")? {
                    expected.push(u32::try_from(
                        item["location"].as_u64().ok_or("missing stage location")?,
                    )?);
                }
            }
            expected.sort_unstable();
            actual.sort_unstable();
            if expected != actual {
                return Err(
                    format!("{key} locations: expected {expected:?}, got {actual:?}").into(),
                );
            }
        }
        Ok(())
    }
}

fn io(
    m: &Module,
    ty: Handle<Type>,
    binding: &Option<Binding>,
    varying: bool,
    into: &mut Vec<(Binding, Ty)>,
) -> Result<()> {
    let inner = &m.types[ty].inner;
    if let Some(mut b) = binding.clone() {
        if let Binding::Location {
            ref mut interpolation,
            ref mut sampling,
            ..
        } = b
            && !varying
        {
            // Interpolation has no meaning on vertex inputs or color outputs.
            *interpolation = None;
            *sampling = None;
        }
        if !matches!(inner, Ty::Scalar(_) | Ty::Vector { .. }) {
            return Err("non-scalar/vector interface".into());
        }
        into.push((b, inner.clone()));
    } else if let Ty::Struct { members, .. } = inner {
        for member in members {
            io(m, member.ty, &member.binding, varying, into)?;
        }
    } else {
        return Err("missing interface binding".into());
    }
    Ok(())
}

pub fn check(module: &Module, layout: &Layout, copy: &Portable) -> Result<Interface> {
    let [ep] = module.entry_points.as_slice() else {
        return Err("expected exactly one entry".into());
    };
    let stage = match layout.stage() {
        Stage::Vertex => ShaderStage::Vertex,
        Stage::Fragment => ShaderStage::Fragment,
        Stage::Compute => ShaderStage::Compute,
    };
    if ep.stage != stage
        || ep.name != CROSS_ENTRY
        || ep.workgroup_size != layout.workgroup()
        || ep.workgroup_size_overrides.is_some()
    {
        return Err(format!(
            "ABI entry mismatch: {:?} {} {:?}",
            ep.stage, ep.name, ep.workgroup_size
        )
        .into());
    }
    let mut pending = expected(layout, copy)?;
    for (_, var) in module.global_variables.iter() {
        let Some(binding) = var.binding else {
            if !matches!(var.space, Space::Private | Space::WorkGroup) {
                return Err("unbound resource".into());
            }
            continue;
        };
        let slot = Slot {
            group: binding.group,
            binding: binding.binding,
        };
        let expected = pending
            .remove(&slot)
            .ok_or_else(|| format!("unexpected or duplicate {slot:?}"))?;
        let actual = resource(module, var)?;
        if actual != expected {
            return Err(format!("{slot:?}: expected {expected:?}, got {actual:?}").into());
        }
    }
    if !pending.is_empty() {
        return Err(format!("missing bindings {pending:?}").into());
    }
    let mut interface = Interface::default();
    for arg in &ep.function.arguments {
        io(
            module,
            arg.ty,
            &arg.binding,
            stage == ShaderStage::Fragment,
            &mut interface.inputs,
        )?;
    }
    if let Some(result) = &ep.function.result {
        io(
            module,
            result.ty,
            &result.binding,
            stage == ShaderStage::Vertex,
            &mut interface.outputs,
        )?;
    }
    Ok(interface)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pipit_pshd::{Binding as ResourceBinding, portable::StorageImage};

    fn module(text: &str) -> Module {
        naga::front::wgsl::parse_str(text).unwrap()
    }

    #[test]
    fn resource_checks_are_independent_of_wgsl_validity() {
        let source = "struct Values { data: array<vec4f> }
struct Params { v: vec4f }
            @group(0) @binding(0) var tex: texture_2d<f32>;
            @group(0) @binding(32) var s: sampler;
            @group(0) @binding(1) var<storage, read> src: Values;
            @group(1) @binding(0) var dest: texture_storage_2d<r8unorm, write>;
            @group(2) @binding(0) var<uniform> u: Params;
            @compute @workgroup_size(4) fn pipit_main() {}";
        let bindings = [
            (Kind::Sampler, 0),
            (Kind::ReadBuffer, 16),
            (Kind::WriteTexture, 0),
            (Kind::Uniform, 16),
        ]
        .map(|(kind, bytes)| ResourceBinding {
            kind,
            bytes,
            slot: 0,
        });
        let layout = Layout::new(Stage::Compute, [4, 1, 1], bindings.to_vec()).unwrap();
        let slot = Slot {
            group: 1,
            binding: 0,
        };
        let copy = Portable {
            spirv: vec![],
            storage: BTreeMap::from([(
                slot,
                StorageImage {
                    format: ImageFormat::R8,
                    write_only: true,
                },
            )]),
        };
        check(&module(source), &layout, &copy).unwrap();
        for (from, to) in [
            ("pipit_main", "pipit_main_1"),
            ("size(4)", "size(2)"),
            ("@binding(32)", "@binding(31)"),
            ("@group(2)", "@group(3)"),
            ("sampler;", "sampler_comparison;"),
            ("array<vec4f>", "array<f32>"),
            ("v: vec4f", "v: vec4f, extra: vec4f"),
            ("r8unorm", "rgba8unorm"),
            ("write>", "read_write>"),
            ("storage, read>", "storage, read_write>"),
            ("texture_2d<f32>", "texture_2d<u32>"),
        ] {
            assert!(
                check(&module(&source.replace(from, to)), &layout, &copy).is_err(),
                "{from}"
            );
        }
    }

    #[test]
    fn locations_and_varying_interpolation_survive_the_writer() {
        let layout = Layout::new(Stage::Vertex, [0; 3], vec![]).unwrap();
        let copy = Portable {
            spirv: vec![],
            storage: BTreeMap::new(),
        };
        let source =
            "struct O { @builtin(position) p: vec4f, @location(1) @interpolate(linear) x: f32 }
            @vertex fn pipit_main(@location(0) x: f32) -> O { return O(vec4f(0.),x); }";
        let inspect = |text: &str| check(&module(text), &layout, &copy).unwrap();
        let original = inspect(source);
        let json = br#"{"inputs":[{"location":0}],"outputs":[{"location":1}]}"#;
        original.verify_locations(json).unwrap();
        for (from, to) in [
            ("location(0)", "location(3)"),
            ("location(1)", "location(2)"),
        ] {
            let different = inspect(&source.replace(from, to));
            assert_ne!(original, different);
            assert!(different.verify_locations(json).is_err());
        }
        assert_ne!(original, inspect(&source.replace("linear", "perspective")));
    }
}
