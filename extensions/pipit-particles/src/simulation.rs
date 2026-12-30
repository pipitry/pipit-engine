//! Deterministic emission/lifecycle. The snapshot oracle and instance stream
//! share ballistic math; the optional mesh renderer still evaluates seeds on GPU.

use crate::{
    ParticleEffect,
    color::{interval, mix, tint},
    schema::*,
};
use std::{
    f32::consts::{PI, TAU},
    sync::Arc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceState {
    Playing,
    Draining,
    Completed,
    Killed,
}

/// Six dense float4 lanes shared by the native and mesh ballistic shaders.
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ParticleSeed {
    pub origin: [f32; 2],
    pub velocity: [f32; 2],
    pub acceleration: [f32; 2],
    pub birth: f32,
    pub lifetime: f32,
    pub size: [f32; 2],
    pub angle: f32,
    pub angular_velocity: f32,
    pub color: [f32; 4],
    pub basis: [f32; 4],
    /// World coordinates captured at birth; local particles use current instance anchor.
    pub anchor: [f32; 2],
    pub minimum_size: [f32; 2],
}

impl Default for ParticleSeed {
    fn default() -> Self {
        Self {
            birth: 0.0,
            lifetime: 0.0,
            origin: [0.0; 2],
            velocity: [0.0; 2],
            acceleration: [0.0; 2],
            angle: 0.0,
            angular_velocity: 0.0,
            size: [0.0; 2],
            minimum_size: [0.0; 2],
            color: [0.0; 4],
            basis: [1.0, 0.0, 0.0, 1.0],
            anchor: [0.0; 2],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParticleGeometry {
    pub emitter: u32,
    pub position: [f32; 2],
    pub corners: [[f32; 2]; 4],
    pub color: [f32; 4],
}

pub struct EmitterState {
    pub particles: Vec<ParticleSeed>,
    /// Changes only when new seeds replace slots, never for ballistic motion.
    pub revision: u64,
    next: u64,
    last_death: f64,
}

pub struct Simulation {
    effect: Arc<ParticleEffect>,
    pub emitters: Vec<EmitterState>,
    seed: u64,
    host_samples: Vec<f32>,
    pub time: f64,
    pub state: InstanceState,
    anchor: [f32; 2],
}

impl Simulation {
    pub fn new(
        effect: Arc<ParticleEffect>,
        seed: u64,
        host_samples: Vec<f32>,
        anchor: [f32; 2],
    ) -> Result<Self, String> {
        if anchor.iter().any(|v| !v.is_finite()) {
            return Err("particle anchor must be finite".into());
        }
        if host_samples.len() != effect.description().sample_count()
            || host_samples
                .iter()
                .any(|v| !v.is_finite() || !(0.0..1.0).contains(v))
        {
            return Err(format!(
                "expected {} host samples in [0,1)",
                effect.description().sample_count()
            ));
        }
        let emitters = effect
            .description()
            .emitters
            .iter()
            .map(|e| EmitterState {
                particles: vec![ParticleSeed::default(); e.capacity as usize],
                revision: 0,
                next: 0,
                last_death: 0.0,
            })
            .collect();
        let mut instance = Self {
            effect,
            emitters,
            seed,
            host_samples,
            time: 0.0,
            state: InstanceState::Playing,
            anchor,
        };
        instance.advance(0.0, anchor)?;
        Ok(instance)
    }

    pub fn effect(&self) -> &ParticleEffect {
        &self.effect
    }

    pub fn anchor(&self) -> [f32; 2] {
        self.anchor
    }

    pub fn advance(&mut self, delta: f32, anchor: [f32; 2]) -> Result<(), String> {
        if !delta.is_finite() || delta < 0.0 || anchor.iter().any(|v| !v.is_finite()) {
            return Err("particle delta must be finite/nonnegative and anchor finite".into());
        }
        self.anchor = anchor;
        if matches!(self.state, InstanceState::Completed | InstanceState::Killed) {
            return Ok(());
        }
        let time = self.time + f64::from(delta);
        if time > f64::from(f32::MAX) {
            return Err("particle clock exceeds GPU float range".into());
        }
        self.time = time;
        let description = self.effect.description();
        let emission_end = if description.duration > 0.0 {
            self.time.min(description.duration)
        } else {
            self.time
        };
        if self.state == InstanceState::Playing {
            for (emitter, state) in description.emitters.iter().zip(&mut self.emitters) {
                // Only the most recent complete cycle can still occupy a slot. Jump over
                // expired cycles during large clock steps without iterating their particles.
                if !emitter.one_shot && emission_end > emitter.start_delay + emitter.cycle * 2.0 {
                    let cycle =
                        ((emission_end - emitter.start_delay) / emitter.cycle).floor() as u64;
                    state.next = state.next.max(
                        cycle
                            .saturating_sub(1)
                            .saturating_mul(u64::from(emitter.capacity)),
                    );
                }
                loop {
                    let slot = (state.next % u64::from(emitter.capacity)) as usize;
                    if emitter.one_shot && state.next >= u64::from(emitter.capacity) {
                        break;
                    }
                    let birth = birth_time(emitter, state.next);
                    if birth > emission_end + 1e-9 {
                        break;
                    }
                    if description.duration > 0.0 && birth >= description.duration {
                        break;
                    }
                    let ordinal = state.next;
                    state.next = state
                        .next
                        .checked_add(1)
                        .ok_or("particle emission sequence overflow")?;
                    if let Some(mut particle) =
                        initialize(emitter, ordinal, self.seed, &self.host_samples)
                    {
                        particle.birth = birth as f32;
                        particle.anchor = anchor;
                        state.last_death =
                            state.last_death.max(birth + f64::from(particle.lifetime));
                        state.particles[slot] = particle;
                        state.revision = state.revision.wrapping_add(1);
                    }
                }
            }
        }
        let exhausted = description
            .emitters
            .iter()
            .zip(&self.emitters)
            .all(|(e, state)| e.one_shot && state.next >= u64::from(e.capacity));
        let deadline = description.duration > 0.0 && self.time + 1e-8 >= description.duration;
        let drained = self
            .emitters
            .iter()
            .all(|e| self.time + 1e-8 >= e.last_death);
        if deadline || (drained && (exhausted || self.state == InstanceState::Draining)) {
            self.state = InstanceState::Completed;
        }
        Ok(())
    }

    pub fn stop_emission(&mut self) {
        if self.state == InstanceState::Playing {
            self.state = InstanceState::Draining;
        }
    }

    pub fn stop_and_clear(&mut self) {
        self.state = InstanceState::Killed;
    }

    /// Explicit CPU oracle for tests and inspection. The renderer never calls this method.
    pub fn snapshot(&self) -> Vec<ParticleGeometry> {
        if matches!(self.state, InstanceState::Completed | InstanceState::Killed) {
            return Vec::new();
        }
        let mut output = Vec::new();
        for (index, (e, state)) in self
            .effect
            .description()
            .emitters
            .iter()
            .zip(&self.emitters)
            .enumerate()
        {
            for particle in &state.particles {
                if let Some(mut geometry) = evaluate(
                    particle,
                    e,
                    self.time as f32,
                    self.anchor,
                    self.effect.description().pixels_per_unit,
                ) {
                    geometry.emitter = index as u32;
                    output.push(geometry);
                }
            }
        }
        output
    }
}

fn birth_time(e: &Emitter, ordinal: u64) -> f64 {
    let slot = ordinal % u64::from(e.capacity);
    let cycle = ordinal / u64::from(e.capacity);
    let mut time = e.start_delay
        + cycle as f64 * e.cycle
        + slot as f64 * e.cycle / f64::from(e.capacity) * (1.0 - f64::from(e.explosiveness));
    if let Initializer::SeededPreset { preset, .. } = e.initializer {
        match preset {
            SeededPreset::Fountain | SeededPreset::Rain => time += 1.0 / 24.0,
            SeededPreset::Spray => {
                time += match slot {
                    0..=3 => 0.0,
                    4..=9 => (slot - 3) as f64 / 18.0,
                    10..=12 => 0.35,
                    _ => (slot - 6) as f64 / 18.0,
                }
            }
            SeededPreset::Burst => {}
        }
    }
    time
}

fn channel(seed: u64, birth: u64, name: u64) -> f32 {
    let mut n = seed ^ name ^ birth.wrapping_mul(0x9e3779b97f4a7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^= n >> 31;
    (n >> 40) as f32 / 16_777_216.0
}
fn vector(m: [f32; 6], p: [f32; 2]) -> [f32; 2] {
    [m[0] * p[0] + m[2] * p[1], m[1] * p[0] + m[3] * p[1]]
}
fn point(m: [f32; 6], p: [f32; 2]) -> [f32; 2] {
    let v = vector(m, p);
    [v[0] + m[4], v[1] + m[5]]
}

fn initialize(e: &Emitter, ordinal: u64, seed: u64, samples: &[f32]) -> Option<ParticleSeed> {
    let mut p = match &e.initializer {
        Initializer::Standard { .. } => init_standard(&e.initializer, ordinal, seed),
        Initializer::HostFragments { .. } => init_host_fragments(&e.initializer, ordinal, samples),
        Initializer::SeededPreset { preset, color } => {
            init_seeded_preset(*preset, *color, ordinal, seed)?
        }
    };
    let standard = matches!(e.initializer, Initializer::Standard { .. });
    if e.local_coords {
        p.basis.copy_from_slice(&e.transform[..4]);
    } else {
        p.origin = point(e.transform, p.origin);
        if standard {
            p.velocity = vector(e.transform, p.velocity);
            let directional_only = matches!(
                &e.initializer,
                Initializer::Standard { gravity, .. } if *gravity == [0.0, 0.0]
            );
            if directional_only {
                let speed = p.velocity[0].hypot(p.velocity[1]);
                let acceleration = p.acceleration[0].hypot(p.acceleration[1]);
                p.acceleration = if speed > 0.0 {
                    [
                        p.velocity[0] / speed * acceleration,
                        p.velocity[1] / speed * acceleration,
                    ]
                } else {
                    [0.0; 2]
                };
            }
        }
    }
    p.size[0] *= e.quad_scale[0];
    p.size[1] *= e.quad_scale[1];
    p.minimum_size[0] *= e.quad_scale[0];
    p.minimum_size[1] *= e.quad_scale[1];
    Some(p)
}

fn init_standard(initializer: &Initializer, ordinal: u64, seed: u64) -> ParticleSeed {
    let Initializer::Standard {
        shape,
        direction,
        spread,
        speed,
        lifetime,
        gravity,
        linear_accel,
        angle,
        angular_velocity,
        scale,
        texture_size,
        color,
    } = initializer
    else {
        unreachable!()
    };
    let mut p = ParticleSeed::default();
    let random = |channel_id| channel(seed, ordinal, channel_id);
    let angle_direction = direction[1].atan2(direction[0]) + mix([-*spread, *spread], random(1));
    let dir = [angle_direction.cos(), angle_direction.sin()];
    p.origin = match shape {
        SpawnShape::Point => [0.0, 0.0],
        SpawnShape::Box { extents } => [
            mix([-extents[0], extents[0]], random(2)),
            mix([-extents[1], extents[1]], random(3)),
        ],
        SpawnShape::Sphere {
            radius,
            surface,
            projected,
        } => {
            let theta = random(2) * TAU;
            let height = random(3);
            let radial = if *surface || *projected {
                (1.0 - height * height).sqrt()
            } else {
                height
            };
            let r = radius
                * radial
                * if *projected && !*surface {
                    random(10)
                } else {
                    1.0
                };
            [theta.cos() * r, theta.sin() * r]
        }
    };
    let speed = mix(*speed, random(4));
    let accel = if speed > 0.0 {
        mix(*linear_accel, random(5))
    } else {
        0.0
    };
    p.velocity = [dir[0] * speed, dir[1] * speed];
    p.acceleration = [gravity[0] + dir[0] * accel, gravity[1] + dir[1] * accel];
    p.lifetime = mix(*lifetime, random(6));
    p.angle = mix(*angle, random(7));
    p.angular_velocity = mix(*angular_velocity, random(8));
    let scale = mix(*scale, random(9));
    p.size = [texture_size[0] * scale, texture_size[1] * scale];
    p.minimum_size = [texture_size[0] * 0.001, texture_size[1] * 0.001];
    p.color = *color;
    p
}

fn init_host_fragments(initializer: &Initializer, ordinal: u64, samples: &[f32]) -> ParticleSeed {
    let Initializer::HostFragments {
        sample_offset,
        center,
        radius,
        speed,
        size,
        lifetime,
        gravity,
        angular_velocity,
    } = initializer
    else {
        unreachable!()
    };
    let mut p = ParticleSeed::default();
    let offset = *sample_offset as usize + ordinal as usize * 3;
    let [a, b, c] = [samples[offset], samples[offset + 1], samples[offset + 2]];
    let angle = a * TAU;
    let direction = [angle.cos(), -angle.sin()];
    p.origin = [
        center[0] + direction[0] * radius * b,
        center[1] + direction[1] * radius * b,
    ];
    p.velocity = [direction[0] * mix(*speed, c), direction[1] * mix(*speed, c)];
    p.acceleration = *gravity;
    p.angle = -angle;
    p.angular_velocity = -mix(*angular_velocity, c);
    p.size = [mix(*size, b); 2];
    p.color = [1.0; 4];
    p.lifetime = *lifetime;
    p
}

fn init_seeded_preset(
    preset: SeededPreset,
    color: [f32; 4],
    ordinal: u64,
    seed: u64,
) -> Option<ParticleSeed> {
    let mut p = ParticleSeed::default();
    let mut birth = ordinal;
    if matches!(preset, SeededPreset::Spray) {
        let extra = channel(seed, 0x3eb3333300000001, 0x98b16f0c081e35a3) < 0.5;
        if (10..13).contains(&ordinal) && !extra {
            return None;
        }
        if !extra && ordinal >= 13 {
            birth -= 3;
        }
        let angle = mix([0.35, 2.8], channel(seed, birth, 0xfc87bddff5efe597));
        let radius = channel(seed, birth, 0xe9e58191676bcdb2);
        let speed = channel(seed, birth, 0x65edb8920515d4e7);
        let scale = channel(seed, birth, 0xd96304232ae53be5);
        let dir = [angle.cos(), -angle.sin()];
        p.origin = [dir[0] * 10.0 * radius.sqrt(), dir[1] * 10.0 * radius.sqrt()];
        p.velocity = [
            dir[0] * mix([60.0, 160.0], speed),
            dir[1] * mix([60.0, 160.0], speed),
        ];
        p.size = [mix([7.0, 12.0], scale); 2];
        p.lifetime = mix([0.35, 0.65], scale);
        p.angular_velocity = -mix([-1.0, 1.0], speed);
        p.acceleration = [0.0, 100.0];
    } else {
        let direction = channel(seed, birth, 0x97ac08617a1fa46b);
        let speed = channel(seed, birth, 0xd77537d0021469c9);
        p.size = [mix([4.0, 9.0], channel(seed, birth, 0x9edeb864122cbcf7)); 2];
        p.lifetime = mix([0.8, 1.4], channel(seed, birth, 0x39baf90f53b5e855));
        match preset {
            SeededPreset::Burst => {
                let angle = direction * TAU;
                let speed = mix([50.0, 180.0], speed);
                p.velocity = [angle.cos() * speed, -angle.sin() * speed];
                p.acceleration = [0.0, 60.0];
            }
            SeededPreset::Fountain => {
                p.origin = [0.0, 50.0];
                p.velocity = [mix([-50.0, 50.0], direction), -mix([150.0, 250.0], speed)];
                p.acceleration = [0.0, 200.0];
            }
            SeededPreset::Rain => {
                let y = channel(seed, birth, 0x1f3b039cff0ec559);
                p.origin = [mix([-100.0, 100.0], direction), -80.0 - mix([-5.0, 5.0], y)];
                p.velocity = [mix([-15.0, 15.0], speed), 80.0];
                p.acceleration = [0.0, 10.0];
            }
            SeededPreset::Spray => unreachable!(),
        }
    }
    p.color = color;
    Some(p)
}

pub(crate) struct Pose {
    pub progress: f32,
    pub size: [f32; 2],
    pub angle: f32,
    center: [f32; 2],
    anchor: [f32; 2],
}

impl Pose {
    pub fn world(&self, offset: [f32; 2], ppu: f32) -> [f32; 2] {
        [
            self.anchor[0] + (self.center[0] + offset[0]) / ppu,
            self.anchor[1] - (self.center[1] + offset[1]) / ppu,
        ]
    }
}

pub(crate) fn pose(p: &ParticleSeed, e: &Emitter, time: f32, anchor: [f32; 2]) -> Option<Pose> {
    let age = time - p.birth;
    if p.lifetime <= 0.0 || age < 0.0 || age >= p.lifetime {
        return None;
    }
    let progress = (age / p.lifetime).clamp(0.0, 1.0);
    let (i, t) = interval(e.scale_curve.len(), progress);
    let scale = mix([e.scale_curve[i], e.scale_curve[i + 1]], t);
    let mut size = [
        (p.size[0] * scale).max(p.minimum_size[0]),
        (p.size[1] * scale).max(p.minimum_size[1]),
    ];
    let mut angle = p.angle + p.angular_velocity * age;
    let velocity = [
        p.velocity[0] + p.acceleration[0] * age,
        p.velocity[1] + p.acceleration[1] * age,
    ];
    let speed = velocity[0].hypot(velocity[1]);
    if e.stretch[2] > 1.0 && speed >= e.stretch[0] && speed > 0.01 {
        size[1] *= (1.0 + (speed - e.stretch[0]) * e.stretch[1]).clamp(1.0, e.stretch[2]);
        angle = velocity[1].atan2(velocity[0]) + PI * 0.5;
    }
    let anchor = if e.local_coords { anchor } else { p.anchor };
    let center = [
        p.origin[0] + p.velocity[0] * age + 0.5 * p.acceleration[0] * age * age,
        p.origin[1] + p.velocity[1] * age + 0.5 * p.acceleration[1] * age * age,
    ];
    let center = if e.local_coords {
        point(e.transform, center)
    } else {
        center
    };
    Some(Pose {
        progress,
        size,
        angle,
        center,
        anchor,
    })
}

/// Mirrors `particle.slang`; used only by explicit snapshot consumers.
pub fn evaluate(
    p: &ParticleSeed,
    e: &Emitter,
    time: f32,
    anchor: [f32; 2],
    ppu: f32,
) -> Option<ParticleGeometry> {
    let pose = pose(p, e, time, anchor)?;
    let Pose {
        progress,
        size,
        angle,
        ..
    } = pose;
    let (i, t) = interval(e.color_curve.len(), progress);
    let curve = std::array::from_fn(|c| mix([e.color_curve[i][c], e.color_curve[i + 1][c]], t));
    let color = tint(p.color, curve, e.fade, progress);
    let mut corners = [[0.0; 2]; 4];
    for (output, corner) in
        corners
            .iter_mut()
            .zip([[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]])
    {
        let x = corner[0] * size[0];
        let y = corner[1] * size[1];
        let rotated = [
            angle.cos() * x - angle.sin() * y,
            angle.sin() * x + angle.cos() * y,
        ];
        let offset = [
            p.basis[0] * rotated[0] + p.basis[2] * rotated[1],
            p.basis[1] * rotated[0] + p.basis[3] * rotated[1],
        ];
        *output = pose.world(offset, ppu);
    }
    Some(ParticleGeometry {
        emitter: 0,
        position: pose.world([0.0; 2], ppu),
        corners,
        color,
    })
}
