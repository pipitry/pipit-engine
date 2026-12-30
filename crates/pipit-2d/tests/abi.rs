use bytemuck::{Pod, Zeroable};
use pipit_2d::native::{
    CameraKey, ImageSample, PresentUniform, QuadInstance, QuadUniform, shaders,
};

/// Keep lane type, order and count under test even without an offline compiler.
fn check_lanes<T: Pod + Zeroable>(name: &str, fields: &[&str]) {
    let (_, body) = shaders::COMMON
        .split_once(&format!("struct {name} {{"))
        .unwrap();
    let (body, _) = body.split_once('}').unwrap();
    let mut declarations = body.split_terminator(';');
    for field in fields {
        assert_eq!(
            declarations.next().unwrap().trim(),
            format!("float4 {field}")
        );
    }
    assert!(declarations.all(|s| s.trim().is_empty()));
    assert_eq!(size_of::<T>(), fields.len() * 16);
    assert_eq!(align_of::<T>(), 16);
}

#[test]
fn storage_and_uniform_lanes_match_slang() {
    check_lanes::<QuadInstance>(
        "QuadInstance",
        &[
            "position_size",
            "anchor_rotation_radius",
            "uv",
            "color",
            "material",
        ],
    );
    check_lanes::<QuadUniform>(
        "QuadUniform",
        &["column0", "column1", "column2", "column3", "draw"],
    );
    check_lanes::<PresentUniform>("PresentUniform", &["grade"]);
    for source in [shaders::VERTEX, shaders::QUAD, shaders::PRESENT] {
        assert!(source.contains("#include \"common.slang\""));
    }
}

#[test]
fn quad_source_bits_are_independent_of_the_destination_encoding() {
    let perspective = CameraKey::perspective(0.49, 0.05, 80.);
    for (key, sample, bits) in [
        (CameraKey::WINDOW, ImageSample::SrgbPma, 6),
        (CameraKey::OFFSCREEN, ImageSample::DecodedSrgbPma, 4),
        (perspective, ImageSample::DecodedSrgbPma, 4),
        (CameraKey::LINEAR, ImageSample::LinearPma, 2),
    ] {
        assert_eq!(key.target_sample(), sample);
        assert_eq!(CameraKey::LINEAR.quad_mode(sample), bits);
        assert_eq!(CameraKey::WINDOW.quad_mode(sample), bits | 1);
        assert_eq!(
            key.quad_mode(ImageSample::Texture),
            u32::from(key != CameraKey::LINEAR)
        );
    }
}

#[test]
fn integer_words_are_bitcast_and_tint_is_premultiplied_once() {
    let instance = QuadInstance {
        position: [4., 2.],
        size: [80., 90.],
        anchor: [0.25, 0.75],
        rotation: 0.1,
        radius: 8.,
        texture_slot: u32::MAX,
        flags: QuadInstance::MASK_RED,
        ..Default::default()
    }
    .with_tint([1., 0.5, 0., 0.5]);
    let lanes: &[[f32; 4]; 5] = bytemuck::cast_ref(&instance);
    assert_eq!(lanes[0], [4., 2., 80., 90.]);
    assert_eq!(lanes[1], [0.25, 0.75, 0.1, 8.]);
    assert_eq!(lanes[2], [0., 0., 1., 1.]);
    assert_eq!(lanes[3], [0.5, 0.25, 0., 0.5]);
    assert_eq!(lanes[4].map(f32::to_bits), [u32::MAX, 2, 0, 0]);
    assert!(shaders::VERTEX.contains("asuint(q.material.y)"));
    assert!(shaders::VERTEX.contains("asuint(camera.draw.x)"));
}
