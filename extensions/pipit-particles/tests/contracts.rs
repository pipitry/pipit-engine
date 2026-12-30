use pipit_particles::*;
#[path = "support/fixture.rs"]
mod fixture;
use fixture::*;
mod batches;

#[test]
fn particle_container_rejects_retired_signatures_and_unknown_versions() {
    let mut bytes = effect(description()).to_bytes().unwrap();
    assert_eq!(&bytes[..8], b"PIPPFX01");
    for magic in [b"OLDPFX01", b"PPTPFX01", b"PIPPFX02"] {
        bytes[..8].copy_from_slice(magic);
        assert!(ParticleEffect::from_bytes(&bytes).is_err());
    }
}

#[test]
fn container_rejects_truncation_trailing_bytes_unknown_fields_and_bad_references() {
    let effect = effect(description());
    let bytes = effect.to_bytes().unwrap();
    let decoded = ParticleEffect::from_bytes(&bytes).unwrap();
    assert_eq!(decoded.to_bytes().unwrap(), bytes);
    assert_eq!(decoded.description().id, effect.description().id);
    assert_eq!(decoded.textures()[0].rgba, effect.textures()[0].rgba);
    for length in [0, 8, 11, bytes.len() - 1] {
        assert!(ParticleEffect::from_bytes(&bytes[..length]).is_err());
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(
        ParticleEffect::from_bytes(&trailing)
            .unwrap_err()
            .contains("trailing")
    );
    let mut unknown = serde_json::to_value(description()).unwrap();
    unknown["emitters"][0]["collision_enabled"] = true.into();
    assert!(serde_json::from_value::<EffectDescription>(unknown).is_err());
    let mut invalid = description();
    invalid.emitters[0].texture = 1;
    assert!(
        ParticleEffect::new(invalid, vec![png()])
            .unwrap_err()
            .contains("texture index")
    );
    let mut invalid = description();
    invalid.emitters[0].transform[0] = f32::NAN;
    assert!(ParticleEffect::new(invalid, vec![png()]).is_err());
    let mut invalid = description();
    invalid.emitters[0].scale_curve.clear();
    assert!(ParticleEffect::new(invalid, vec![png()]).is_err());
    assert!(ParticleEffect::new(description(), vec![vec![0; 32]]).is_err());
}

#[test]
fn world_particles_keep_birth_anchor_while_local_particles_follow_host() {
    let mut description = description();
    let world = description.emitters[0].clone();
    let mut local = world.clone();
    local.name = "local".into();
    local.local_coords = true;
    description.emitters.push(local);
    let mut simulation = Simulation::new(effect(description), 42, vec![], [1.0, 2.0]).unwrap();
    simulation.advance(0.25, [1.0, 2.0]).unwrap();
    let before = simulation.snapshot();
    simulation.advance(0.0, [4.0, 5.0]).unwrap();
    let after = simulation.snapshot();
    for (before, after) in before.iter().zip(&after) {
        let delta = if before.emitter == 0 {
            [0.0, 0.0]
        } else {
            [3.0, 3.0]
        };
        for (axis, delta) in delta.into_iter().enumerate() {
            assert!((after.position[axis] - before.position[axis] - delta).abs() < 1e-6);
        }
    }
    let revisions: Vec<_> = simulation.emitters.iter().map(|e| e.revision).collect();
    simulation.advance(0.25, [4.0, 5.0]).unwrap();
    assert_eq!(
        revisions,
        simulation
            .emitters
            .iter()
            .map(|e| e.revision)
            .collect::<Vec<_>>(),
        "ballistic motion must not mutate/upload birth seeds"
    );
}

#[test]
fn snapshots_evaluate_ballistic_motion_and_scale_from_initial_conditions() {
    let mut simulation = Simulation::new(effect(description()), 7, vec![], [0.0; 2]).unwrap();
    let seed = simulation.emitters[0].particles[0];
    let start = simulation.snapshot()[0].clone();
    simulation.advance(0.5, [0.0; 2]).unwrap();
    let actual = simulation.snapshot()[0].clone();
    let t = simulation.time as f32;
    for axis in 0..2 {
        let sign = if axis == 0 { 1.0 } else { -1.0 };
        let expected = start.position[axis]
            + sign * (seed.velocity[axis] * t + 0.5 * seed.acceleration[axis] * t * t)
                / simulation.effect().description().pixels_per_unit;
        assert!((actual.position[axis] - expected).abs() < 1e-6);
    }
    assert!(
        actual.corners[1][0] - actual.corners[0][0] < start.corners[1][0] - start.corners[0][0]
    );
    simulation.advance(0.5, [0.0; 2]).unwrap();
    assert_eq!(simulation.state, InstanceState::Completed);
    assert!(simulation.snapshot().is_empty());
}

#[test]
fn host_samples_preserve_direction_radius_size_speed_spin_correlations() {
    let mut description = description();
    description.emitters[0].initializer = Initializer::HostFragments {
        sample_offset: 0,
        center: [2.0, -1.0],
        radius: 20.0,
        speed: [50.0, 150.0],
        size: [10.0, 30.0],
        lifetime: 1.0,
        gravity: [0.0, 80.0],
        angular_velocity: [-2.0, 2.0],
    };
    let mut small = description.emitters[0].clone();
    small.name = "small".into();
    small.capacity = 2;
    if let Initializer::HostFragments { sample_offset, .. } = &mut small.initializer {
        *sample_offset = 12;
    }
    description.emitters.push(small);
    let effect = effect(description);
    assert_eq!(effect.description().sample_count(), 18);
    let mut samples = [0.25, 0.2, 0.1].repeat(6);
    samples[4] = 0.8; // second radius/size channel
    samples[8] = 0.9; // third speed/spin channel
    let simulation = Simulation::new(effect.clone(), u64::MAX, samples.clone(), [0.0; 2]).unwrap();
    let p = &simulation.emitters[0].particles;
    assert!((p[0].velocity[0]).abs() < 1e-4);
    assert!(p[0].velocity[1] < 0.0);
    assert_eq!(p[0].velocity, p[1].velocity);
    assert!(p[1].origin[1] < p[0].origin[1] && p[1].size[0] > p[0].size[0]);
    assert_eq!(p[0].origin, p[2].origin);
    assert_eq!(p[0].size, p[2].size);
    assert!(p[2].velocity[1] < p[0].velocity[1] && p[2].angular_velocity < p[0].angular_velocity);
    let other_seed = Simulation::new(effect.clone(), 0, samples, [0.0; 2]).unwrap();
    assert_eq!(
        p, &other_seed.emitters[0].particles,
        "host samples must be independent of template seed"
    );
    assert!(Simulation::new(effect.clone(), 0, vec![0.; 18], [0., f32::NAN]).is_err());
    for invalid in [
        vec![],
        vec![0.0; 17],
        vec![1.0; 18],
        vec![f32::NAN; 18],
        vec![-0.01; 18],
        vec![0.; 19],
    ] {
        assert!(Simulation::new(effect.clone(), 0, invalid, [0.0; 2]).is_err());
    }
}

#[test]
fn seeded_presets_use_all_seed_bits_and_emission_is_frame_partition_independent() {
    let mut description = description();
    let emitter = &mut description.emitters[0];
    emitter.initializer = Initializer::SeededPreset {
        preset: SeededPreset::Fountain,
        color: [1.0; 4],
    };
    emitter.one_shot = false;
    emitter.capacity = 48;
    emitter.cycle = 2.0;
    emitter.explosiveness = 0.0;
    description.duration = 0.0;
    let effect = effect(description);
    let mut a = Simulation::new(effect.clone(), 42, vec![], [0.0; 2]).unwrap();
    let mut b = Simulation::new(effect.clone(), 42, vec![], [0.0; 2]).unwrap();
    let mut high = Simulation::new(effect, 42 | (1 << 40), vec![], [0.0; 2]).unwrap();
    a.advance(0.5, [0.0; 2]).unwrap();
    for _ in 0..4 {
        b.advance(0.125, [0.0; 2]).unwrap();
    }
    high.advance(0.5, [0.0; 2]).unwrap();
    assert_eq!(a.snapshot(), b.snapshot());
    assert_ne!(a.snapshot(), high.snapshot());
    let births = a.emitters[0].revision;
    a.stop_emission();
    a.advance(0.25, [0.0; 2]).unwrap();
    assert_eq!(a.state, InstanceState::Draining);
    assert_eq!(births, a.emitters[0].revision);
    a.advance(2.0, [0.0; 2]).unwrap();
    assert_eq!(a.state, InstanceState::Completed);
    high.stop_and_clear();
    assert_eq!(high.state, InstanceState::Killed);
    assert!(high.snapshot().is_empty());
}

#[test]
fn local_affine_transform_applies_to_the_entire_particle_quad() {
    let mut source = description();
    source.emitters[0].local_coords = true;
    let mut transformed = source.clone();
    let matrix = [0.0, 2.0, -0.5, 0.0, 30.0, -10.0];
    transformed.emitters[0].transform = matrix;
    let ppu = source.pixels_per_unit;
    let mut a = Simulation::new(effect(source), 4, vec![], [0.0; 2]).unwrap();
    let mut b = Simulation::new(effect(transformed), 4, vec![], [0.0; 2]).unwrap();
    a.advance(0.25, [0.0; 2]).unwrap();
    b.advance(0.25, [0.0; 2]).unwrap();
    for (a, b) in a.snapshot().iter().zip(b.snapshot()) {
        for (a, b) in a.corners.iter().zip(b.corners) {
            let pixel = [a[0] * ppu, -a[1] * ppu];
            let expected = [
                (matrix[0] * pixel[0] + matrix[2] * pixel[1] + matrix[4]) / ppu,
                -(matrix[1] * pixel[0] + matrix[3] * pixel[1] + matrix[5]) / ppu,
            ];
            assert!((b[0] - expected[0]).abs() < 1e-6 && (b[1] - expected[1]).abs() < 1e-6);
        }
    }
}
