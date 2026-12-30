//! Backend-neutral instance stream. One retained stream per simulation lets a
//! preview advance without invalidating any paused game draws (and vice versa).

use crate::{
    BlendMode, InstanceState, ParticleClockId, ParticleClocks, ParticleSeed, Simulation,
    color::tint, format::MAX_PARTICLES, simulation::pose,
};
use std::{mem::offset_of, ops::Range};

/// Four consecutive 16-byte lanes in `shaders/particle.slang`. The last three
/// words are integer *bits*, not floating point conversions. No host padding.
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ParticleGpuInstance {
    pub position: [f32; 2],
    /// Full quad size in world units, before rotation and the batch basis.
    pub scale: [f32; 2],
    pub uv: [f32; 4],
    /// Premultiplied in author space. Linear RGB can exceed one.
    pub rgba: [f32; 4],
    /// Clockwise radians in author coordinates (Y down).
    pub rotation: f32,
    pub blend: u32,
    pub texture_slot: u32,
    pub linear: u32,
}

const _: () = {
    type I = ParticleGpuInstance;
    assert!(size_of::<I>() == 64 && align_of::<I>() == 16);
    assert!(offset_of!(I, position) == 0 && offset_of!(I, scale) == 8);
    assert!(offset_of!(I, uv) == 16 && offset_of!(I, rgba) == 32);
    assert!(offset_of!(I, rotation) == 48 && offset_of!(I, blend) == 52);
    assert!(offset_of!(I, texture_slot) == 56 && offset_of!(I, linear) == 60);
    assert!(BlendMode::Normal as u32 == 0 && BlendMode::Add as u32 == 1);
    assert!(BlendMode::Subtract as u32 == 2 && BlendMode::Multiply as u32 == 3);
};

/// A contiguous run; transparent effects must not be regrouped across other draws.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleBatch {
    pub instances: Range<u32>,
    pub texture_slot: u32,
    pub blend: BlendMode,
    /// Column-major local affine basis. Keeping this per draw preserves shear.
    pub basis: [f32; 4],
}

impl ParticleBatch {
    /// Vertex uniform: world-to-clip (scale XY, offset XY), basis, base index.
    /// The bounded instance range fits exactly in the numeric float base.
    pub fn vertex_uniform(&self, world_to_clip: [f32; 4]) -> [[f32; 4]; 3] {
        [
            world_to_clip,
            self.basis,
            [self.instances.start as f32, 0.0, 0.0, 0.0],
        ]
    }
}

/// Borrowed until the next mutation. `dirty` is relative to the preceding
/// successful emission, not a GPU acknowledgement. Draw only the listed ranges.
pub struct ParticleFrame<'a> {
    pub instances: &'a [ParticleGpuInstance],
    pub batches: &'a [ParticleBatch],
    /// Number of seed slots evaluated (zero on a cache hit).
    pub evaluated: usize,
    /// Nonempty instance data needs upload. Removing all draws requires no write.
    pub dirty: bool,
}

impl ParticleFrame<'_> {
    pub fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(self.instances)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct TextureFrame {
    slot: u32,
    uv: [f32; 4],
}

struct Plan {
    index: usize,
    constant_curves: bool,
    revision: u64,
}

impl Plan {
    fn stationary(&self, seed: &ParticleSeed) -> bool {
        self.constant_curves
            && seed.velocity == [0.0; 2]
            && seed.acceleration == [0.0; 2]
            && seed.angular_velocity == 0.0
    }
}

/// Owns the simulation so no outside mutation can bypass cache invalidation.
pub struct ParticleBatchEmitter {
    simulation: Simulation,
    pending_owner: Option<u64>,
    pub clock: ParticleClockId,
    plans: Vec<Plan>,
    textures: Vec<TextureFrame>,
    instances: Vec<ParticleGpuInstance>,
    batches: Vec<ParticleBatch>,
    has_local: bool,
    /// None until the first draw and after an explicit invalidation. Otherwise
    /// the next time to evaluate even if no new seeds have been written.
    static_until: Option<f32>,
}

impl ParticleBatchEmitter {
    /// Reject oversized effects before reserving output; never truncate a draw.
    /// The upper bound is the same as for a validated container (1,000,000).
    pub fn new(
        simulation: Simulation,
        clock: ParticleClockId,
        limit: usize,
    ) -> Result<Self, String> {
        let effect = simulation.effect();
        let emitters = &effect.description().emitters;
        let total: usize = emitters.iter().map(|e| e.capacity as usize).sum();
        if total > limit || limit > MAX_PARTICLES as usize {
            return Err("particle instance budget exceeded".into());
        }
        if simulation.emitters.len() != emitters.len()
            || simulation
                .emitters
                .iter()
                .zip(emitters)
                .any(|(state, e)| state.particles.len() != e.capacity as usize)
        {
            return Err("particle seed storage does not match effect".into());
        }
        let mut plans = Vec::with_capacity(emitters.len());
        for (index, (e, colors)) in emitters.iter().zip(effect.color_luts()).enumerate() {
            let constant_curves = colors.knots().is_empty()
                && e.fade == [0.0, 1.0]
                && e.scale_curve.iter().all(|&s| s == e.scale_curve[0]);
            plans.push(Plan {
                index,
                constant_curves,
                revision: 0,
            });
        }
        plans.sort_unstable_by_key(|p| (emitters[p.index].draw_order, p.index));
        let textures = (0..effect.textures().len())
            .map(|i| TextureFrame {
                slot: i as u32,
                uv: [0.0, 0.0, 1.0, 1.0],
            })
            .collect();
        Ok(Self {
            instances: Vec::with_capacity(total),
            batches: Vec::with_capacity(emitters.len()),
            has_local: emitters.iter().any(|e| e.local_coords),
            pending_owner: None,
            clock,
            simulation,
            plans,
            textures,
            static_until: None,
        })
    }

    pub fn simulation(&self) -> &Simulation {
        &self.simulation
    }

    /// Request one completion for this playback, scoped to its host's owner ID.
    /// A terminal playback cannot be rearmed.
    pub fn with_owner(mut self, owner: u64) -> Self {
        if matches!(
            self.simulation.state,
            InstanceState::Playing | InstanceState::Draining
        ) {
            self.pending_owner = Some(owner);
        }
        self
    }

    /// Drain the terminal notification `(owner, killed)`. Multiple views or
    /// paused frames can observe the final state, but only one consumes it.
    pub fn take_finished(&mut self) -> Option<(u64, bool)> {
        let killed = match self.simulation.state {
            InstanceState::Completed => false,
            InstanceState::Killed => true,
            _ => return None,
        };
        Some((self.pending_owner.take()?, killed))
    }

    /// Native full-texture draws in the same stable painter order as the CPU
    /// batches. Only the uniform changes when the clock or local anchor moves.
    pub fn ballistic_draws(
        &self,
        world_to_clip: [f32; 4],
        encoded: bool,
    ) -> impl Iterator<Item = crate::ballistic::Draw<'_>> {
        self.plans.iter().filter_map(move |plan| {
            self.simulation
                .ballistic_draw(plan.index, world_to_clip, encoded)
        })
    }

    pub fn stop_emission(&mut self) {
        self.simulation.stop_emission();
    }

    pub fn stop_and_clear(&mut self) {
        self.simulation.stop_and_clear();
        self.instances.clear();
        self.batches.clear();
    }

    /// Map an effect texture to a host atlas slot and normalized `[u0,v0,u1,v1]`.
    pub fn set_texture_frame(
        &mut self,
        texture: usize,
        slot: u32,
        uv: [f32; 4],
    ) -> Result<(), String> {
        let frame = self
            .textures
            .get_mut(texture)
            .ok_or("unknown particle texture")?;
        if !uv.iter().all(|x| (0.0..=1.0).contains(x)) || uv[0] >= uv[2] || uv[1] >= uv[3] {
            return Err("invalid particle UV frame".into());
        }
        let next = TextureFrame { slot, uv };
        if *frame != next {
            *frame = next;
            self.static_until = None;
        }
        Ok(())
    }

    /// Advance only this stream's clock. A zero step reuses the last output
    /// unless this is the initial draw, an atlas edit, or a moved local anchor.
    pub fn emit_instances(
        &mut self,
        clocks: &ParticleClocks,
        anchor: [f32; 2],
    ) -> Result<ParticleFrame<'_>, String> {
        let delta = clocks.delta(self.clock);
        let moved = self.simulation.anchor() != anchor;
        let previous = self.simulation.time as f32;
        if delta != 0.0 || moved {
            // A failed advance (e.g. sequence overflow) can leave partial births.
            self.simulation
                .advance(delta, anchor)
                .inspect_err(|_| self.static_until = None)?;
        }
        let time = self.simulation.time as f32;
        let mut evaluated = 0;
        let mut dirty = false;
        if matches!(
            self.simulation.state,
            InstanceState::Completed | InstanceState::Killed
        ) {
            self.instances.clear();
            self.batches.clear();
        } else if self.static_until.is_none()
            || (moved && self.has_local)
            || (delta > 0.0 && self.needs_evaluation(previous, time))
        {
            (evaluated, dirty) = self.rebuild(time);
        }
        Ok(ParticleFrame {
            instances: &self.instances,
            batches: &self.batches,
            evaluated,
            dirty,
        })
    }

    fn needs_evaluation(&self, previous: f32, time: f32) -> bool {
        (time != previous && self.static_until.is_some_and(|deadline| time >= deadline))
            || self
                .plans
                .iter()
                .any(|p| p.revision != self.simulation.emitters[p.index].revision)
    }

    fn rebuild(&mut self, time: f32) -> (usize, bool) {
        let description = self.simulation.effect().description();
        let ppu = description.pixels_per_unit;
        let mut written = 0;
        let mut evaluated = 0;
        let mut dirty = false;
        self.batches.clear();
        let mut deadline = f32::INFINITY;
        let luts = self.simulation.effect().color_luts();
        for plan in &mut self.plans {
            let e = &description.emitters[plan.index];
            let state = &self.simulation.emitters[plan.index];
            plan.revision = state.revision;
            let texture = self.textures[e.texture as usize];
            let first = written;
            evaluated += state.particles.len();
            for seed in &state.particles {
                let Some(p) = pose(seed, e, time, self.simulation.anchor()) else {
                    if seed.birth > time {
                        deadline = deadline.min(seed.birth);
                    }
                    continue;
                };
                // Wake conservatively before rounded age can reach lifetime.
                deadline = if plan.stationary(seed) {
                    deadline.min(seed.birth + seed.lifetime.next_down())
                } else {
                    time
                };
                let curve = luts[plan.index].sample(p.progress);
                let [r, g, b, a] = tint(seed.color, curve, e.fade, p.progress);
                let instance = ParticleGpuInstance {
                    position: p.world([0.0; 2], ppu),
                    scale: p.size.map(|v| v / ppu),
                    uv: texture.uv,
                    rgba: [r * a, g * a, b * a, a],
                    rotation: p.angle,
                    blend: e.blend as u32,
                    texture_slot: texture.slot,
                    linear: u32::from(description.linear),
                };
                if let Some(slot) = self.instances.get_mut(written) {
                    if *slot != instance {
                        *slot = instance;
                        dirty = true;
                    }
                } else {
                    self.instances.push(instance);
                    dirty = true;
                }
                written += 1;
            }
            if first != written {
                let basis = if e.local_coords {
                    [
                        e.transform[0],
                        e.transform[1],
                        e.transform[2],
                        e.transform[3],
                    ]
                } else {
                    [1.0, 0.0, 0.0, 1.0]
                };
                append_batch(
                    &mut self.batches,
                    ParticleBatch {
                        instances: first as u32..written as u32,
                        texture_slot: texture.slot,
                        blend: e.blend,
                        basis,
                    },
                );
            }
        }
        self.instances.truncate(written);
        self.static_until = Some(deadline);
        (evaluated, dirty)
    }
}

fn append_batch(batches: &mut Vec<ParticleBatch>, batch: ParticleBatch) {
    if let Some(last) = batches.last_mut()
        && last.texture_slot == batch.texture_slot
        && last.blend == batch.blend
        && last.basis == batch.basis
    {
        last.instances.end = batch.instances.end;
    } else {
        batches.push(batch);
    }
}
