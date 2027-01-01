use super::{BTreeMap, Edits, Inst, Module, Resource, Result, emit};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageFormat {
    Rgba8,
    R8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StorageImage {
    pub format: ImageFormat,
    pub write_only: bool,
}

pub(super) fn analyze(
    module: &Module<'_>,
    edits: &mut Edits,
    id: u32,
    resource: &Resource,
    loads: &BTreeMap<u32, Inst<'_>>,
) -> Result<StorageImage> {
    let ty = module.defs[&resource.ty];
    let format = match ty.a[7] {
        4 => ImageFormat::Rgba8,
        15 => ImageFormat::R8,
        _ => return Err(ty.error("unknown or unsupported storage image format")),
    };
    // Over-approximate reachability: inspect every use in every block, even
    // dead code. No pointer escape is permitted by loads(); no loaded handle
    // may escape here. Never infer access from the (possibly shared) type.
    let (mut read, mut write) = (false, false);
    for &i in &module.ops {
        for (index, value) in i.uses() {
            if !loads.contains_key(&value) {
                continue;
            }
            match (i.op, index) {
                (5 | 71, 0) | (104, 2) => (), // metadata or OpImageQuerySize
                (98, 2) => read = true,
                (99, 0) => write = true,
                _ => {
                    return Err(
                        i.error(&format!("unexpected storage image use %{value} from %{id}"))
                    );
                }
            }
        }
    }
    if !(write || read) || (read && resource.non_readable) {
        return Err(module.defs[&id].error("missing storage access or conflicting NonReadable"));
    }
    if !read && !resource.non_readable {
        emit(&mut edits.decorations, 71, &[id, 25]);
    }
    Ok(StorageImage {
        format,
        write_only: !read,
    })
}
