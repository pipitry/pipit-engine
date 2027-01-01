//! Authoritative version-one metadata for the self-contained particle container.
//! Positions use pixels (positive Y down), velocities use pixels/s, and angles use radians.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectDescription {
    pub version: u32,
    pub id: String,
    pub bounds: [f32; 4],
    pub pixels_per_unit: f32,
    /// Zero means continuous. Nonzero bounds the entire effect, including its drain.
    pub duration: f64,
    /// True for linear HDR colors; false for sRGB colors.
    pub linear: bool,
    pub emitters: Vec<Emitter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Emitter {
    pub name: String,
    pub texture: u32,
    pub local_coords: bool,
    /// Column-major affine basis X, basis Y, origin.
    pub transform: [f32; 6],
    pub draw_order: i32,
    /// Texture dimensions divided by the authored normalization dimensions.
    pub quad_scale: [f32; 2],
    pub capacity: u32,
    pub start_delay: f64,
    pub one_shot: bool,
    /// Emission cycle length, independent of randomized individual lifetimes.
    pub cycle: f64,
    pub explosiveness: f32,
    pub blend: BlendMode,
    pub initializer: Initializer,
    /// Uniformly spaced normalized-lifetime samples; at least two samples.
    pub scale_curve: Vec<f32>,
    pub color_curve: Vec<[f32; 4]>,
    /// Smoothstep fade-in end and fade-out start. `[0, 1]` disables fading.
    pub fade: [f32; 2],
    /// Velocity-aligned stretch: [minimum speed (pixels/s), factor per pixel/s, maximum].
    /// A maximum of one disables stretch.
    pub stretch: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    Normal,
    Add,
    Subtract,
    Multiply,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpawnShape {
    Point,
    Box {
        extents: [f32; 2],
    },
    Sphere {
        radius: f32,
        surface: bool,
        projected: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Initializer {
    Standard {
        shape: SpawnShape,
        direction: [f32; 2],
        spread: f32,
        speed: [f32; 2],
        lifetime: [f32; 2],
        gravity: [f32; 2],
        /// Constant acceleration along the initial direction; no dynamic radial/tangential forces.
        linear_accel: [f32; 2],
        angle: [f32; 2],
        angular_velocity: [f32; 2],
        scale: [f32; 2],
        texture_size: [f32; 2],
        color: [f32; 4],
    },
    /// Every particle consumes three host values: direction, radius/size, speed/angular velocity.
    HostFragments {
        sample_offset: u32,
        center: [f32; 2],
        radius: f32,
        speed: [f32; 2],
        size: [f32; 2],
        lifetime: f32,
        gravity: [f32; 2],
        angular_velocity: [f32; 2],
    },
    /// Fixed recipes with correlated channels and their own birth schedule, using the full u64 seed.
    SeededPreset {
        preset: SeededPreset,
        color: [f32; 4],
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeededPreset {
    Burst,
    Fountain,
    Rain,
    Spray,
}

impl EffectDescription {
    pub fn sample_count(&self) -> usize {
        self.emitters
            .iter()
            .filter_map(|e| match e.initializer {
                Initializer::HostFragments { sample_offset, .. } => {
                    Some(sample_offset as usize + e.capacity as usize * 3)
                }
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }
}
