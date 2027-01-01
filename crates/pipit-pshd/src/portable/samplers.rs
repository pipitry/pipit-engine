use super::{BTreeMap, Edits, Inst, Module, Result, Slot, emit};

/// Share a single sampler type and intern UniformConstant pointers, including
/// the case where a separate read texture already has the right pointer type.
#[derive(Default)]
pub(super) struct Types {
    sampler: Option<u32>,
    pointers: BTreeMap<u32, u32>,
}

impl Types {
    fn pointer(&mut self, module: &mut Module<'_>, edits: &mut Edits, ty: u32) -> Result<u32> {
        if let Some(&id) = self.pointers.get(&ty) {
            return Ok(id);
        }
        let ptr = if let Some(i) = module
            .ops
            .iter()
            .find(|i| i.op == 32 && i.a[1..] == [0, ty])
        {
            i.a[0]
        } else {
            let id = module.fresh()?;
            emit(&mut edits.types, 32, &[id, 0, ty]);
            id
        };
        self.pointers.insert(ty, ptr);
        Ok(ptr)
    }

    pub fn split(
        &mut self,
        module: &mut Module<'_>,
        edits: &mut Edits,
        id: u32,
        slot: Slot,
        loads: &BTreeMap<u32, Inst<'_>>,
    ) -> Result<()> {
        let var = module.defs[&id];
        let combined = module.defs[&var.a[0]].a[2];
        let image = module.defs[&combined].a[1];
        check_uses(module, loads, image)?;
        let sampler = if let Some(ty) = self.sampler {
            ty
        } else if let Some(i) = module.ops.iter().find(|i| i.op == 26) {
            i.a[0]
        } else {
            let ty = module.fresh()?;
            emit(&mut edits.types, 26, &[ty]);
            ty
        };
        self.sampler = Some(sampler);
        let image_ptr = self.pointer(module, edits, image)?;
        let sampler_ptr = self.pointer(module, edits, sampler)?;
        let separate = module.fresh()?;
        emit(&mut edits.decorations, 71, &[separate, 34, slot.group]);
        emit(&mut edits.decorations, 71, &[separate, 33, slot.binding]);
        // Keep the original variable ID, name and decorations on the texture.
        emit(
            edits.replacements.entry(var.at).or_default(),
            59,
            &[image_ptr, id, 0],
        );
        emit(&mut edits.variables, 59, &[sampler_ptr, separate, 0]);
        for (&result, load) in loads {
            let texture = module.fresh()?;
            let state = module.fresh()?;
            let dst = edits.replacements.entry(load.at).or_default();
            emit(dst, 61, &[image, texture, id]);
            emit(dst, 61, &[sampler, state, separate]);
            emit(dst, 86, &[combined, result, texture, state]);
        }
        Ok(())
    }
}

fn check_uses(module: &Module<'_>, loads: &BTreeMap<u32, Inst<'_>>, image: u32) -> Result<()> {
    for &i in &module.ops {
        for (index, id) in i.uses() {
            let Some(load) = loads.get(&id) else {
                continue;
            };
            if matches!(i.op, 5 | 71) {
                continue;
            }
            // OpSampledImage can only be consumed within its own block.
            let sample = matches!(i.op, 87 | 88) || (i.op == 100 && i.a[0] == image);
            if !sample || index != 2 || load.block != i.block || load.at >= i.at {
                return Err(i.error(&format!("unexpected use of combined load %{id}")));
            }
        }
    }
    Ok(())
}
