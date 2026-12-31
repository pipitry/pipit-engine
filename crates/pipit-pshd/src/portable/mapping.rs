use crate::{Binding, Kind, Layout};

/// Read sets contain at most 16 sampled pairs, 8 textures and 8 buffers.
pub const SEPARATE_SAMPLER_BASE: u32 = 32;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Slot {
    pub group: u32,
    pub binding: u32,
}

/// In Layout order. The original descriptor becomes the texture for a pair;
/// only its separate sampler occupies a new slot. Never renumber Metal indices.
pub fn locations(layout: &Layout) -> impl Iterator<Item = (Binding, Slot, Option<Slot>)> {
    layout
        .bindings()
        .iter()
        .copied()
        .zip(layout.locations())
        .map(|(b, loc)| {
            let slot = Slot {
                group: loc.set,
                binding: loc.binding,
            };
            let sampler = (b.kind == Kind::Sampler).then_some(Slot {
                group: loc.set,
                binding: SEPARATE_SAMPLER_BASE + b.slot,
            });
            (b, slot, sampler)
        })
}
