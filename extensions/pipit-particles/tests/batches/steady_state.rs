//! Count only the calling test thread. No sampling or heap reads on the hot path.
use super::{description, game, stationary, stream};
use pipit_particles::{BlendMode, ParticleClockId};
use std::hint::black_box;
#[path = "../support/probe.rs"]
mod probe;
use probe::allocations;

#[test]
fn positive_control_detects_zeroed_allocation_and_growth() {
    let count = allocations(|| {
        let mut data = black_box(vec![0_u8; 64]);
        data.reserve(1024);
        black_box(data);
    });
    assert!(count >= 2);
    println!("positive control: {count} allocations");
}

const ACTIVE: usize = 2_000;
const FRAMES: usize = 256;

#[test]
fn two_thousand_live_particles_step_reseed_and_freeze_without_allocating() {
    let mut desc = description();
    desc.duration = 0.0;
    let e = &mut desc.emitters[0];
    e.capacity = 1_000;
    e.one_shot = false;
    e.cycle = 0.5;
    e.color_curve = (0..=256)
        .map(|i| {
            let t = i as f32 / 256.0;
            [1.0 - t, t, 1.0, 1.0 - t]
        })
        .collect();
    let mut add = e.clone();
    add.name = "glow".into();
    add.blend = BlendMode::Add;
    desc.emitters.push(add);
    let mut emitter = stream(desc, ParticleClockId::Game);
    let warm = emitter.emit_instances(&game(0.0), [0.0; 2]).unwrap();
    let ptr = warm.bytes().as_ptr();
    let active = allocations(|| {
        for _ in 0..FRAMES {
            let frame = emitter.emit_instances(&game(1.0 / 64.0), [0.0; 2]).unwrap();
            assert_eq!(frame.instances.len(), ACTIVE);
            assert_eq!(frame.batches.len(), 2);
            assert_eq!(frame.evaluated, ACTIVE);
            assert!(frame.dirty);
            assert_eq!(black_box(frame.bytes()).as_ptr(), ptr);
        }
    });
    assert_eq!(active, 0);
    let sim = emitter.simulation();
    assert_eq!(sim.time, 4.0);
    assert!(sim.emitters.iter().all(|s| s.revision == 9_000));
    let mut still = stationary();
    still.emitters[0].capacity = ACTIVE as u32;
    let mut fixed = stream(still, ParticleClockId::Game);
    assert!(fixed.emit_instances(&game(0.0), [0.0; 2]).unwrap().dirty);
    let cached = allocations(|| {
        for _ in 0..FRAMES {
            let frozen = emitter.emit_instances(&game(0.0), [0.0; 2]).unwrap();
            let stationary = fixed.emit_instances(&game(1.0 / 512.0), [0.0; 2]).unwrap();
            for frame in [frozen, stationary] {
                assert_eq!(frame.evaluated, 0);
                assert!(!frame.dirty);
                assert_eq!(black_box(frame.bytes()).len(), ACTIVE * 64);
            }
        }
    });
    assert_eq!(cached, 0);
    assert_eq!(
        (emitter.simulation().time, fixed.simulation().time),
        (4.0, 0.5)
    );
    println!(
        "{ACTIVE} live x {FRAMES} frames, 8 reseeds: {active} allocations; frozen + stationary x {FRAMES}: {cached} allocations, 0 evaluations, 0 dirty frames"
    );
}
