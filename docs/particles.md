# Particle effects and GPU data

`ParticleEffect` stores a typed emitter description and 8-bit PNG textures in
`PIPPFX01`. Use `to_bytes` and `from_bytes` to round-trip the asset. A simulation
owns its seed, current anchor and slots; the effect can be shared. Supply exactly
one host sample in [0, 1) for each sample the description requests.

## A self-contained burst

Use `pipit-particles = "0.1"` and `image = { version = "0.25", default-features = false, features = ["png"] }`.
This makes a one-pixel texture, advances four particles and reuses their instance
data while the gameplay clock is paused.

```rust
use image::{ImageEncoder, codecs::png::PngEncoder};
use pipit_particles::{
    BlendMode, EffectDescription, Emitter, Initializer, InstanceState, ParticleEffect, Simulation,
    SpawnShape,
};
use std::sync::Arc;

let mut png = Vec::new();
PngEncoder::new(&mut png)
    .write_image(&[255; 4], 1, 1, image::ExtendedColorType::Rgba8)
    .unwrap();

let effect = Arc::new(
    ParticleEffect::new(
        EffectDescription {
            version: 1,
            id: "spark".into(),
            bounds: [-64.0, -64.0, 128.0, 128.0],
            pixels_per_unit: 100.0,
            duration: 1.0,
            linear: false,
            emitters: vec![Emitter {
                name: "main".into(),
                texture: 0,
                local_coords: false,
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                draw_order: 0,
                quad_scale: [1.0; 2],
                capacity: 4,
                start_delay: 0.0,
                one_shot: true,
                cycle: 1.0,
                explosiveness: 1.0,
                blend: BlendMode::Normal,
                scale_curve: vec![1.0, 0.0],
                color_curve: vec![[1.0; 4]; 2],
                fade: [0.0, 1.0],
                stretch: [0.0, 0.0, 1.0],
                initializer: Initializer::Standard {
                    shape: SpawnShape::Point,
                    direction: [0.0, -1.0],
                    spread: 0.5,
                    speed: [40.0, 80.0],
                    lifetime: [0.5, 1.0],
                    gravity: [0.0, 120.0],
                    linear_accel: [0.0; 2],
                    angle: [0.0; 2],
                    angular_velocity: [0.0; 2],
                    scale: [1.0; 2],
                    texture_size: [8.0, 8.0],
                    color: [1.0; 4],
                },
            }],
        },
        vec![png],
    )
    .unwrap(),
);

let mut sim = Simulation::new(effect, 42, vec![], [0.0, 0.0]).unwrap();
sim.advance(0.25, [0.0, 0.0]).unwrap();
assert_eq!(sim.state, InstanceState::Playing);
assert_eq!(sim.snapshot().len(), 4);

use pipit_particles::{ParticleBatchEmitter, ParticleClockId, ParticleClocks};
let mut stream = ParticleBatchEmitter::new(sim, ParticleClockId::Game, 4).unwrap();
stream.set_texture_frame(0, 7, [0.0, 0.0, 0.5, 0.5]).unwrap();
let clocks = ParticleClocks { game_dt: 0.0, preview_dt: 0.1 };
let first = stream.emit_instances(&clocks, [0.0; 2]).unwrap();
assert_eq!(first.batches[0].texture_slot, 7);
assert_eq!(first.bytes().len(), 4 * 64);
assert!(first.dirty);
let paused = stream.emit_instances(&clocks, [0.0; 2]).unwrap();
assert_eq!(paused.evaluated, 0);
assert!(!paused.dirty);
```

## Choose a rendering path

**CPU evaluation.** Construct `ParticleBatchEmitter` with a budget at least as
large as the total slot count and at most 1,000,000. Overflow is an error, not a
truncated frame. Emission advances its simulation on the selected clock. Draw
in `(draw_order, original index)` order. Only consecutive draws that agree on
texture, blend and affine basis can merge. Shared color tables are sampled before
tint, fade and premultiplication.

A `ParticleFrame` borrows its batches. Always use the current ranges, even if
`dirty` is false: the visible prefix can shrink to zero without a byte change.
Re-upload after a skipped transfer, lost device or buffer change.

| Byte offset | 64-byte `ParticleGpuInstance` |
| --- | --- |
| 0 | Center XY and width/height before rotation |
| 16 | Normalized UV endpoints |
| 32 | Premultiplied author-space RGBA |
| 48 | Clockwise radians, blend, texture slot, linear flag; last three are u32 bit patterns |

The [instance shader](../extensions/pipit-particles/shaders/particle.slang)
uses vertex storage slot 0 and a 48-byte vertex uniform. Draw six vertices per
instance starting at zero. The uniform already includes the first-instance index.
Bind straight sRGB bytes as RGBA8 UNORM with no automatic decode. Select the
matching Normal, Add, Subtract or Multiply pipeline.

**GPU ballistics.** Advance the simulation once and use `ballistic_draw` instead
of evaluating positions on the CPU. Bind the 96-byte seed records and 16-byte
curve samples at vertex storage slots 0 and 1. Upload seeds on revision changes,
curves on source changes, and both after device loss. Send 96 bytes of `Params`
each frame. Draw six vertices for every slot, including inactive slots that the
shader culls. Local particles use the current anchor; world particles keep their
birth anchor.

**GPU submission.** Enable `gpu` for `gpu::Shaders::parse` or use the original
`sdl::Shaders` path with `sdl`. `BallisticShaders::parse` checks the logical
entries, stages and independent ABI before the device selects a payload. Reserve
transfer capacity for the larger of the atlas and the full instance buffer.
The first batch initializes or loads the single-sample RGBA8 target. Empty
frames are idle, not clears. Only a successful submission establishes the next
upload baseline.
