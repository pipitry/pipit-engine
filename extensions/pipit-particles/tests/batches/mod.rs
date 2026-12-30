use super::{description, effect, emitter, png};
use pipit_particles::*;
use std::sync::Arc;

mod steady_state;

fn stream(description: EffectDescription, clock: ParticleClockId) -> ParticleBatchEmitter {
    let sim = Simulation::new(effect(description), 42, vec![], [0.0; 2]).unwrap();
    ParticleBatchEmitter::new(sim, clock, 2_000).unwrap()
}

fn game(dt: f32) -> ParticleClocks {
    ParticleClocks {
        game_dt: dt,
        preview_dt: 0.0,
    }
}

#[test]
fn ballistic_draws_keep_birth_bytes_and_draw_order_across_game_ticks() {
    let mut d = description();
    let mut local = emitter();
    local.name = "first".into();
    local.draw_order = -1;
    local.local_coords = true;
    local.blend = BlendMode::Multiply;
    d.emitters.push(local);
    let mut stream = stream(d, ParticleClockId::Game);
    let projection = [1., 1., 0., 0.];
    let births = stream
        .ballistic_draws(projection, true)
        .map(|d| {
            assert_eq!(d.seed_bytes().len(), 4 * 96);
            assert_eq!(d.params.bytes().len(), 96);
            assert_eq!(d.curve_bytes().len(), 4 * 16);
            (d.revision, d.seed_bytes().to_vec(), d.curves.as_ptr())
        })
        .collect::<Vec<_>>();
    assert_eq!(births.len(), 2);
    stream.emit_instances(&game(0.25), [3., 4.]).unwrap();
    let draws = stream.ballistic_draws(projection, true).collect::<Vec<_>>();
    assert_eq!(draws[0].params.curve_counts, [2, 2, 1, 1]);
    assert_eq!(draws[1].params.curve_counts, [2, 2, 0, 1]);
    for (draw, (revision, seeds, curves)) in draws.iter().zip(births) {
        assert_eq!(draw.params.time_space[0], 0.25);
        assert_eq!(draw.params.anchor_fade, [3., 4., 0., 1.]);
        assert_eq!(draw.revision, revision);
        assert_eq!(draw.seed_bytes(), seeds);
        assert_eq!(draw.curves.as_ptr(), curves);
    }
    stream.stop_and_clear();
    assert_eq!(stream.ballistic_draws(projection, false).count(), 0);
}

#[test]
fn compressed_knots_preserve_hdr_and_bound_interpolation_error() {
    let mut desc = description();
    let constant = [2.25, 0.0, 0.25, 0.5];
    desc.emitters[0].color_curve = vec![constant; 4096];
    let mut varied = emitter();
    varied.name = "varying".into();
    varied.color_curve = vec![[0.0; 4], [0.3, 0.0, 0.65, 0.41], [3.0, 0.0, 1.0, 0.8]];
    desc.emitters.push(varied);
    let asset = effect(desc);
    let original = asset.to_bytes().unwrap();
    let lut = asset.color_luts();
    assert!(std::ptr::eq(lut, asset.color_luts()));
    assert!(lut[0].knots().is_empty());
    assert_eq!(lut[0].sample(0.55), constant);
    assert_eq!(size_of_val(lut[1].knots()), 12);
    assert_eq!(lut[1].sample(-1.0), [0.0; 4]);
    let peak = [3.0, 0.0, 1.0, 0.8];
    assert_eq!(lut[1].sample(1.5), peak);
    let e = &asset.description().emitters[1];
    let seed = ParticleSeed {
        lifetime: 1.0,
        color: [1.0; 4],
        ..Default::default()
    };
    for step in 0..256 {
        let t = step as f32 / 256.0;
        let expected = evaluate(&seed, e, t, [0.0; 2], 1.0).unwrap().color;
        let actual = lut[1].sample(t);
        for c in 0..4 {
            assert!((expected[c] - actual[c]).abs() <= peak[c] / 510.0 + 1e-6);
        }
    }
    assert_eq!(original, asset.to_bytes().unwrap());
    let sim = Simulation::new(asset.clone(), 0, vec![], [0.0; 2]).unwrap();
    let mut stream = ParticleBatchEmitter::new(sim, ParticleClockId::Game, 8).unwrap();
    let frame = stream.emit_instances(&game(0.5), [0.0; 2]).unwrap();
    let [r, g, b, a] = lut[1].sample(0.5);
    assert_eq!(frame.instances[4].rgba, [r * a, g * a, b * a, a]);
}

#[test]
fn stream_matches_snapshot_under_shear_stretch_fade_and_paused_local_motion() {
    let mut desc = description();
    desc.linear = true;
    let e = &mut desc.emitters[0];
    e.transform = [0.0, 2.0, -0.4, 0.2, 32.0, 16.0];
    e.local_coords = true;
    e.stretch = [5.0, 0.1, 3.0];
    e.fade = [0.5, 0.75];
    e.color_curve = vec![[6.0, 1.0, 0.0, 0.5]; 2];
    let mut output = stream(desc, ParticleClockId::Game);
    for (dt, anchor) in [(0.25, [0.0; 2]), (0.0, [2.0, 3.0])] {
        let frame = output.emit_instances(&game(dt), anchor).unwrap();
        assert!(frame.dirty);
        let record = frame.instances[0];
        let [xx, xy, yx, yy] = frame.batches[0].basis;
        let geometry = &output.simulation().snapshot()[0];
        assert_eq!(record.position, geometry.position);
        assert_eq!(record.rgba, [1.5, 0.25, 0.0, 0.25]);
        assert_eq!(record.linear, 1);
        let (sin, cos) = record.rotation.sin_cos();
        for ([u, v], corner) in [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]
            .into_iter()
            .zip(geometry.corners)
        {
            let x = u * record.scale[0];
            let y = v * record.scale[1];
            let (a, b) = (cos * x - sin * y, sin * x + cos * y);
            assert!((record.position[0] + xx * a + yx * b - corner[0]).abs() < 1e-6);
            assert!((record.position[1] - xy * a - yy * b - corner[1]).abs() < 1e-6);
        }
    }
}

#[test]
fn ordered_runs_merge_only_adjacent_compatible_materials() {
    use BlendMode::*;
    let mut desc = description();
    desc.emitters = [
        (Normal, 0, 4),
        (Add, 0, -2),
        (Add, 0, -2),
        (Subtract, 1, 0),
        (Multiply, 0, 2),
        (Normal, 1, 4),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (blend, texture, draw_order))| Emitter {
        name: format!("layer-{i}"),
        texture,
        blend,
        draw_order,
        capacity: 1,
        ..emitter()
    })
    .collect();
    let asset = Arc::new(ParticleEffect::new(desc, vec![png(), png()]).unwrap());
    let sim = || Simulation::new(asset.clone(), 42, vec![], [0.0; 2]).unwrap();
    for limit in [0, 5, 1_000_001, usize::MAX] {
        assert!(ParticleBatchEmitter::new(sim(), ParticleClockId::Game, limit).is_err());
    }
    let mut output = ParticleBatchEmitter::new(sim(), ParticleClockId::Game, 6).unwrap();
    let frame = output.emit_instances(&game(0.0), [0.0; 2]).unwrap();
    let runs: Vec<_> = frame
        .batches
        .iter()
        .map(|b| (b.instances.clone(), b.blend, b.texture_slot))
        .collect();
    assert_eq!(
        runs,
        [
            (0..2, Add, 0),
            (2..3, Subtract, 1),
            (3..4, Multiply, 0),
            (4..5, Normal, 0),
            (5..6, Normal, 1)
        ]
    );
    assert_eq!(frame.batches[2].vertex_uniform([0.0; 4])[2][0], 3.0);
    let uv = [0.125, 0.25, 0.875, 1.0];
    assert!(output.set_texture_frame(2, 0, uv).is_err());
    assert!(output.set_texture_frame(1, 0, [f32::NAN; 4]).is_err());
    output.set_texture_frame(1, 0, uv).unwrap();
    let remapped = output.emit_instances(&game(0.0), [0.0; 2]).unwrap();
    assert!(remapped.dirty);
    assert_eq!(remapped.batches.len(), 4);
    assert_eq!(remapped.batches[3].instances, 4..6);
    assert_eq!(remapped.instances[2].uv, uv);
    assert_eq!(remapped.instances[2].texture_slot, 0);
    assert_eq!(remapped.instances[2].blend, 2);
    assert_eq!(remapped.bytes().len(), 6 * 64);
    assert_eq!(remapped.bytes().as_ptr().align_offset(16), 0);
    assert_eq!(
        bytemuck::cast_slice::<u8, ParticleGpuInstance>(remapped.bytes()),
        remapped.instances
    );
}

#[test]
fn clocks_are_independent_and_clear_removes_cached_draws() {
    let mut a = stream(description(), ParticleClockId::Game);
    let mut b = stream(description(), ParticleClockId::Preview);
    let clocks = ParticleClocks {
        game_dt: 0.0,
        preview_dt: 0.125,
    };
    let original = a.emit_instances(&clocks, [0.0; 2]).unwrap().instances[0];
    let paused = a.emit_instances(&clocks, [5.0; 2]).unwrap();
    assert_eq!(paused.evaluated, 0);
    assert!(!paused.dirty);
    assert_eq!(paused.instances[0], original);
    assert_ne!(
        b.emit_instances(&clocks, [0.0; 2]).unwrap().instances[0],
        original
    );
    assert_eq!((a.simulation().time, b.simulation().time), (0.0, 0.125));
    assert!(a.emit_instances(&game(-1.0), [0.0; 2]).is_err());
    assert!(a.emit_instances(&game(0.0), [f32::NAN; 2]).is_err());
    a.stop_and_clear();
    let empty = a.emit_instances(&clocks, [5.0; 2]).unwrap();
    assert!(empty.instances.is_empty() && empty.batches.is_empty() && !empty.dirty);
    b.stop_emission();
    assert_eq!(b.simulation().state, InstanceState::Draining);
    b.clock = ParticleClockId::Game;
    assert!(
        b.emit_instances(&game(1.0), [0.0; 2])
            .unwrap()
            .instances
            .is_empty()
    );
    assert_eq!(b.simulation().state, InstanceState::Completed);
}

fn stationary() -> EffectDescription {
    let mut desc = description();
    desc.duration = 0.0;
    let e = &mut desc.emitters[0];
    e.scale_curve.fill(1.0);
    if let Initializer::Standard { speed, gravity, .. } = &mut e.initializer {
        *speed = [0.0; 2];
        *gravity = [0.0; 2];
    }
    desc
}

#[test]
fn stationary_cache_wakes_for_birth_then_death_without_new_seeds() {
    let mut desc = stationary();
    let e = &mut desc.emitters[0];
    e.capacity = 2;
    e.explosiveness = 0.0;
    let mut output = stream(desc, ParticleClockId::Game);
    // At 0.5s slot 1 spawns. At 1s slot 0 dies, leaving an identical prefix.
    let expected = [
        (1, 2, true),
        (2, 2, true),
        (2, 0, false),
        (1, 2, false),
        (1, 0, false),
        (0, 0, false),
    ];
    for step in expected {
        let frame = output.emit_instances(&game(0.25), [0.0; 2]).unwrap();
        assert_eq!((frame.instances.len(), frame.evaluated, frame.dirty), step);
    }
}

#[test]
fn terminal_edges_belong_to_one_host_and_one_clock() {
    let mut d = description();
    let mut local = emitter();
    local.name = "moving".into();
    local.local_coords = true;
    d.emitters.push(local);
    let shared = effect(d);
    let spawn = |clock, owner| {
        let sim = Simulation::new(shared.clone(), 7, vec![], [0.; 2]).unwrap();
        ParticleBatchEmitter::new(sim, clock, 8)
            .unwrap()
            .with_owner(owner)
    };
    let mut game_a = spawn(ParticleClockId::Game, 7);
    let mut preview_a = spawn(ParticleClockId::Preview, 9);
    let mut game_b = spawn(ParticleClockId::Game, 7);
    let clocks = ParticleClocks {
        game_dt: 0.25,
        preview_dt: 0.5,
    };
    let first = game_a
        .emit_instances(&clocks, [0.; 2])
        .unwrap()
        .instances
        .to_vec();
    preview_a.emit_instances(&clocks, [0.; 2]).unwrap();
    assert_eq!(
        [
            game_a.simulation().time,
            preview_a.simulation().time,
            game_b.simulation().time
        ],
        [0.25, 0.5, 0.]
    );
    let moved = game_a
        .emit_instances(&ParticleClocks::default(), [3., -2.])
        .unwrap();
    assert_eq!(moved.instances.len(), 8);
    assert_eq!(moved.instances[..4], first[..4]);
    for (before, after) in first[4..].iter().zip(&moved.instances[4..]) {
        let [x, y] = before.position;
        assert_eq!(after.position, [x + 3., y - 2.]);
    }
    game_a.stop_emission();
    assert!(
        !game_a
            .emit_instances(&game(0.25), [0.; 2])
            .unwrap()
            .instances
            .is_empty()
    );
    assert_eq!(game_a.simulation().state, InstanceState::Draining);
    assert_eq!(game_a.take_finished(), None);
    for expected in [Some((7, false)), None] {
        let empty = game_a.emit_instances(&game(1.), [0.; 2]).unwrap();
        assert!(empty.instances.is_empty());
        assert_eq!(game_a.simulation().state, InstanceState::Completed);
        assert_eq!(game_a.take_finished(), expected);
    }
    assert_eq!(preview_a.take_finished(), None);
    assert_eq!(game_b.take_finished(), None);
    assert_eq!(game_b.simulation().state, InstanceState::Playing);
    assert_eq!(game_a.with_owner(9).take_finished(), None);
}

#[test]
fn continuous_births_stop_before_clear_and_kill_is_consumed_once() {
    let mut d = description();
    d.duration = 0.;
    d.emitters[0].one_shot = false;
    let mut fountain = stream(d, ParticleClockId::Game).with_owner(9);
    let revision = |e: &ParticleBatchEmitter| e.simulation().emitters[0].revision;
    let initial = revision(&fountain);
    fountain.emit_instances(&game(1.25), [0.; 2]).unwrap();
    let last = revision(&fountain);
    assert!(last > initial);
    fountain.stop_emission();
    assert_eq!(
        fountain
            .emit_instances(&game(0.25), [0.; 2])
            .unwrap()
            .instances
            .len(),
        4
    );
    assert_eq!(revision(&fountain), last);
    assert_eq!(fountain.take_finished(), None);
    for expected in [Some((9, true)), None] {
        fountain.stop_and_clear();
        let frame = fountain.emit_instances(&game(10.), [0.; 2]).unwrap();
        assert!(frame.batches.is_empty());
        assert_eq!(revision(&fountain), last);
        assert_eq!(fountain.take_finished(), expected);
    }
}

#[test]
fn warmup_emits_four_blend_slots_with_matching_ballistic_seeds() {
    use BlendMode::*;
    let modes = [Normal, Add, Subtract, Multiply];
    let mut d = description();
    d.emitters = modes
        .map(|blend| Emitter {
            blend,
            name: format!("{blend:?}"),
            capacity: 3,
            ..emitter()
        })
        .into();
    let mut all = stream(d, ParticleClockId::Preview);
    let frame = all.emit_instances(&game(0.), [0.; 2]).unwrap();
    assert_eq!(frame.batches.len(), 4);
    for (index, run) in frame.batches.iter().enumerate() {
        assert_eq!(run.blend, modes[index]);
        assert_eq!(run.instances.len(), 3);
        assert!(
            run.instances
                .clone()
                .all(|i| frame.instances[i as usize].blend == index as u32)
        );
    }
    let draws = all
        .ballistic_draws([1., 1., 0., 0.], true)
        .map(|draw| {
            assert_eq!(draw.seed_bytes().len(), 3 * 96);
            assert_eq!(
                draw.params.curve_counts[2],
                u32::from(draw.emitter.blend == Multiply)
            );
            draw.emitter.blend
        })
        .collect::<Vec<_>>();
    assert_eq!(draws, modes);
}
