//! Validate the imported module against the independent host layout before
//! handing it to the driver. Never retry a rejected WGSL module as SPIR-V.
use super::*;
use naga::{AddressSpace as Space, ImageClass, StorageAccess as Access, TypeInner as Ty};
use pshd::portable::{self, Slot};
use std::collections::BTreeMap;
use w::{BindingType as B, BufferBindingType as BT};

const ABI: Error = Error::Shader("shader ABI mismatch");
pub(crate) type Entries = [Vec<w::BindGroupLayoutEntry>; 4];

impl Native {
    pub fn shader(
        &self,
        p: Payload<'_>,
        layout: &Layout,
        formats: &Formats,
        groups: &mut Entries,
    ) -> Result<w::ShaderModule, Error> {
        self.stage_limits(layout)?;
        let (module, text) = match p.format {
            Format::Wgsl => {
                let text = std::str::from_utf8(p.code).map_err(|_| ABI)?;
                (
                    naga::front::wgsl::parse_str(text)
                        .map_err(|e| driver("parse WGSL", e.emit_to_string(text)))?,
                    Some(text),
                )
            }
            Format::SpirV => {
                let copy = portable::normalize(p.code, layout)
                    .map_err(|e| driver("normalize SPIR-V", e))?;
                let m = naga::front::spv::parse_u8_slice(
                    &copy.spirv,
                    &naga::front::spv::Options {
                        adjust_coordinate_space: false,
                        strict_capabilities: true,
                        ..Default::default()
                    },
                )
                .map_err(|e| driver("parse SPIR-V", e))?;
                (m, None)
            }
            _ => return Err(ABI),
        };
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .map_err(|e| driver("validate shader", format!("{e:?}")))?;
        self.reflect(&module, p.entry, layout, formats, groups)?;
        let source = match text {
            Some(s) => w::ShaderSource::Wgsl(s.into()),
            None => w::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        };
        self.scoped("create shader", || {
            self.device.create_shader_module(w::ShaderModuleDescriptor {
                label: Some(p.entry),
                source,
            })
        })
    }
    fn reflect(
        &self,
        module: &naga::Module,
        entry: &str,
        layout: &Layout,
        formats: &Formats,
        groups: &mut Entries,
    ) -> Result<(), Error> {
        let [ep] = module.entry_points.as_slice() else {
            return Err(ABI);
        };
        let (stage, visibility) = match layout.stage() {
            Stage::Vertex => (naga::ShaderStage::Vertex, w::ShaderStages::VERTEX),
            Stage::Fragment => (naga::ShaderStage::Fragment, w::ShaderStages::FRAGMENT),
            Stage::Compute => (naga::ShaderStage::Compute, w::ShaderStages::COMPUTE),
        };
        if ep.name != entry
            || ep.stage != stage
            || ep.workgroup_size != layout.workgroup()
            || ep.workgroup_size_overrides.is_some()
            || !module.overrides.is_empty()
        {
            return Err(ABI);
        }
        let mut vars = BTreeMap::new();
        for (_, var) in module.global_variables.iter() {
            if let Some(b) = var.binding {
                if vars
                    .insert(
                        Slot {
                            group: b.group,
                            binding: b.binding,
                        },
                        var,
                    )
                    .is_some()
                {
                    return Err(ABI);
                }
            } else if !matches!(var.space, Space::Private | Space::WorkGroup) {
                return Err(ABI);
            }
        }
        for (abi, slot, sampler) in portable::locations(layout) {
            for loc in [Some(slot), sampler].into_iter().flatten() {
                let var = vars.remove(&loc).ok_or(ABI)?;
                let ty = self.binding_type(module, var, abi, loc != slot, formats)?;
                groups[loc.group as usize].push(w::BindGroupLayoutEntry {
                    binding: loc.binding,
                    visibility,
                    ty,
                    count: None,
                });
            }
        }
        if !vars.is_empty() {
            return Err(ABI);
        }
        Ok(())
    }
    fn binding_type(
        &self,
        m: &naga::Module,
        var: &naga::GlobalVariable,
        abi: pshd::Binding,
        separate: bool,
        formats: &Formats,
    ) -> Result<B, Error> {
        let dimension = w::TextureViewDimension::D2;
        let buffer = |ty| B::Buffer {
            ty,
            has_dynamic_offset: abi.kind == Kind::Uniform,
            min_binding_size: NonZeroU64::new(abi.bytes.into()),
        };
        let ty = &m.types[var.ty].inner;
        match (abi.kind, var.space, ty) {
            (Kind::Sampler, Space::Handle, Ty::Sampler { comparison: false }) if separate => {
                Ok(B::Sampler(w::SamplerBindingType::Filtering))
            }
            (
                Kind::Sampler | Kind::ReadTexture,
                Space::Handle,
                Ty::Image {
                    dim: naga::ImageDimension::D2,
                    arrayed: false,
                    class:
                        ImageClass::Sampled {
                            kind: naga::ScalarKind::Float,
                            multi: false,
                        },
                },
            ) if !separate => Ok(B::Texture {
                sample_type: w::TextureSampleType::Float {
                    filterable: abi.kind == Kind::Sampler,
                },
                view_dimension: dimension,
                multisampled: false,
            }),
            (
                Kind::WriteTexture,
                Space::Handle,
                Ty::Image {
                    dim: naga::ImageDimension::D2,
                    arrayed: false,
                    class: ImageClass::Storage { format, access },
                },
            ) => {
                let expected = formats[abi.slot as usize].ok_or(ABI)?;
                let read = access.contains(Access::LOAD);
                if !matches!(
                    (format, expected),
                    (naga::StorageFormat::R8Unorm, TextureFormat::R8Unorm)
                        | (naga::StorageFormat::Rgba8Unorm, TextureFormat::Rgba8Unorm)
                ) || !access.contains(Access::STORE)
                    || access.contains(Access::ATOMIC)
                    || !self.storage(expected, read)
                {
                    return Err(ABI);
                }
                Ok(B::StorageTexture {
                    access: if read {
                        w::StorageTextureAccess::ReadWrite
                    } else {
                        w::StorageTextureAccess::WriteOnly
                    },
                    format: pixel(expected),
                    view_dimension: dimension,
                })
            }
            (Kind::Uniform, Space::Uniform, Ty::Struct { span, .. }) if *span == abi.bytes => {
                Ok(buffer(BT::Uniform))
            }
            (
                Kind::ReadBuffer | Kind::WriteBuffer,
                Space::Storage { access },
                Ty::Struct { members, .. },
            ) => {
                let [field] = members.as_slice() else {
                    return Err(ABI);
                };
                let read_only = abi.kind == Kind::ReadBuffer;
                let expected = if read_only {
                    Access::LOAD
                } else {
                    Access::LOAD | Access::STORE
                };
                if field.offset != 0
                    || access != expected
                    || !matches!(m.types[field.ty].inner,Ty::Array{size:naga::ArraySize::Dynamic,stride,..} if stride==abi.bytes)
                {
                    return Err(ABI);
                }
                Ok(buffer(BT::Storage { read_only }))
            }
            _ => Err(ABI),
        }
    }
    pub fn pipeline_layout(
        &self,
        entries: Entries,
        count: usize,
    ) -> Result<(w::PipelineLayout, Groups), Error> {
        let dynamic = entries
            .iter()
            .flatten()
            .filter(|e| {
                matches!(
                    e.ty,
                    B::Buffer {
                        has_dynamic_offset: true,
                        ..
                    }
                )
            })
            .count();
        if dynamic > self.limits.max_dynamic_uniform_buffers_per_pipeline_layout as usize
            || count > self.limits.max_bind_groups as usize
        {
            return Err(Error::InvalidLimits);
        }
        self.scoped("create pipeline layout", || {
            let groups: Groups = entries
                .iter()
                .take(count)
                .map(|e| {
                    (!e.is_empty()).then(|| {
                        self.device
                            .create_bind_group_layout(&w::BindGroupLayoutDescriptor {
                                label: None,
                                entries: e,
                            })
                    })
                })
                .collect();
            let refs: Vec<_> = groups.iter().map(Option::as_ref).collect();
            let pipeline = self
                .device
                .create_pipeline_layout(&w::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &refs,
                    immediate_size: 0,
                });
            (pipeline, groups)
        })
    }
}
