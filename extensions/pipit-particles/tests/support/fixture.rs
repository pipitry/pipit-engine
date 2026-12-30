use image::{ImageEncoder, codecs::png::PngEncoder};
use pipit_particles::*;
use std::sync::Arc;

pub fn png() -> Vec<u8> {
    png_rgba([255; 4])
}

pub fn png_rgba(pixel: [u8; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixel, 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

pub fn emitter() -> Emitter {
    Emitter {
        name: "fixture".into(),
        texture: 0,
        local_coords: false,
        transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        quad_scale: [1.0; 2],
        draw_order: 0,
        capacity: 4,
        start_delay: 0.0,
        one_shot: true,
        cycle: 1.0,
        explosiveness: 1.0,
        blend: BlendMode::Normal,
        scale_curve: vec![1.0, 0.5],
        color_curve: vec![[1.0; 4]; 2],
        fade: [0.0, 1.0],
        stretch: [0.0, 0.0, 1.0],
        initializer: Initializer::Standard {
            shape: SpawnShape::Point,
            direction: [1.0, 0.0],
            spread: 0.0,
            speed: [40.0; 2],
            lifetime: [1.0; 2],
            gravity: [0.0, 20.0],
            linear_accel: [0.0; 2],
            angle: [0.0; 2],
            angular_velocity: [0.0; 2],
            scale: [1.0; 2],
            texture_size: [12.0, 6.0],
            color: [1.0; 4],
        },
    }
}
pub fn description() -> EffectDescription {
    EffectDescription {
        version: 1,
        id: "fixture".into(),
        bounds: [-100.0, -100.0, 200.0, 200.0],
        pixels_per_unit: 100.0,
        duration: 1.0,
        linear: false,
        emitters: vec![emitter()],
    }
}
pub fn effect(description: EffectDescription) -> Arc<ParticleEffect> {
    Arc::new(ParticleEffect::new(description, vec![png()]).unwrap())
}
