//! Native ballistic draws. Each emitter has two persistent storage bindings:
//! birth slots (replace on revision change) and immutable full-precision knots.
//! Advance `Simulation` with `clocks.delta(clock_id)`; only `Params` tracks motion.
use crate::{BlendMode, Emitter, InstanceState, ParticleEffect, ParticleSeed, Simulation};
use bytemuck::{Pod, Zeroable};
use std::mem::offset_of;

/// First the scale samples (X only), then straight RGBA samples.
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct CurveSample(pub [f32; 4]);

pub(crate) type Curves = Box<[Box<[CurveSample]>]>;

impl ParticleEffect {
    fn ballistic_curves(&self) -> &[Box<[CurveSample]>] {
        self.curves.get_or_init(|| {
            self.description()
                .emitters
                .iter()
                .map(|e| {
                    e.scale_curve
                        .iter()
                        .map(|&x| CurveSample([x, 0., 0., 0.]))
                        .chain(e.color_curve.iter().copied().map(CurveSample))
                        .collect()
                })
                .collect()
        })
    }
}

/// Vertex set 1, binding 0. Packed like particle.slang plus an orthographic view.
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Params {
    /// Elapsed seconds, pixels/unit, local flag, linear author flag.
    pub time_space: [f32; 4],
    pub anchor_fade: [f32; 4],
    pub stretch: [f32; 4],
    /// Scale count, color count, multiply flag, encoded output flag.
    pub curve_counts: [u32; 4],
    pub emitter_origin: [f32; 4],
    /// XY scale, XY translation.
    pub world_to_clip: [f32; 4],
}

const _: () = {
    macro_rules! record {
        ($ty:ty, $($field:ident: $byte:literal),+) => {
            assert!(size_of::<$ty>() == 96 && align_of::<$ty>() == 16);
            $(assert!(offset_of!($ty, $field) == $byte);)+
        };
    }
    record!(ParticleSeed, origin: 0, velocity: 8, acceleration: 16, birth: 24, lifetime: 28,
        size: 32, angle: 40, angular_velocity: 44, color: 48, basis: 64, anchor: 80, minimum_size: 88);
    record!(Params, time_space: 0, anchor_fade: 16, stretch: 32, curve_counts: 48,
        emitter_origin: 64, world_to_clip: 80);
    assert!(size_of::<CurveSample>() == 16 && align_of::<CurveSample>() == 16);
};

impl Params {
    pub fn bytes(&self) -> &[u8] {
        bytemuck::bytes_of(self)
    }
}

/// Bind the complete slices at vertex storage slots 0 and 1, respectively.
/// Draw six procedural vertices per slot, including inactive slots (culled on GPU).
pub struct Draw<'a> {
    pub seeds: &'a [ParticleSeed],
    pub curves: &'a [CurveSample],
    pub revision: u64,
    pub params: Params,
    pub emitter: &'a Emitter,
}

impl Draw<'_> {
    pub fn seed_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self.seeds)
    }
    pub fn curve_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self.curves)
    }
}

impl Simulation {
    /// Extract a single emitter without evaluating positions or allocating after
    /// the first curve bake. Skip completed effects and reject invalid indices.
    pub fn ballistic_draw(
        &self,
        index: usize,
        world_to_clip: [f32; 4],
        encoded: bool,
    ) -> Option<Draw<'_>> {
        if matches!(self.state, InstanceState::Completed | InstanceState::Killed) {
            return None;
        }
        let description = self.effect().description();
        let e = description.emitters.get(index)?;
        let state = self.emitters.get(index)?;
        if state.particles.len() != e.capacity as usize
            || !world_to_clip.into_iter().all(f32::is_finite)
        {
            return None;
        }
        let [x, y] = self.anchor();
        let [min, factor, max] = e.stretch;
        Some(Draw {
            seeds: &state.particles,
            revision: state.revision,
            curves: &self.effect().ballistic_curves()[index],
            emitter: e,
            params: Params {
                time_space: [
                    self.time as f32,
                    description.pixels_per_unit,
                    f32::from(e.local_coords),
                    f32::from(description.linear),
                ],
                anchor_fade: [x, y, e.fade[0], e.fade[1]],
                stretch: [min, factor, max, 0.],
                curve_counts: [
                    e.scale_curve.len() as u32,
                    e.color_curve.len() as u32,
                    u32::from(e.blend == BlendMode::Multiply),
                    u32::from(encoded),
                ],
                emitter_origin: [e.transform[4], e.transform[5], 0., 0.],
                world_to_clip,
            },
        })
    }
}
