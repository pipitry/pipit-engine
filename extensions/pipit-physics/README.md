# pipit-physics

Deterministic Q12.20 fixed-point 2D motion, swept AABB collision, and
fixed-timestep ECS primitives for Pipit. Depend directly on `pipit-physics` without a renderer, window or device.

## Native fixed steps

Defaults are empty. The native host uses `pipit-ecs` tables, the same Q12.20
integrator as the legacy host and a 60 Hz clock. Drive it either by exact replay
or by registering `physics_tick` once per pass, not both for the same tick.

```rust
use pipit_physics::{FixedMotion, FixedVelocity, PhysicsWorld, Vec2, physics_tick, step_physics};
let mut world = PhysicsWorld::default();
world.bodies.spawn((FixedMotion::default(), FixedVelocity::linear(Vec2::X)));
let mut plan = pipit_ecs::Schedule::new([0]).unwrap();
plan.add_system(0, "physics", physics_tick).unwrap();
plan.run(&mut world).unwrap();
step_physics(&mut world, 59);
assert_eq!(world.clock.step(), 60);
```

## Stable native math

Import `pipit_physics::math` in shared code. Its vectors, `Rect`, `Quat`,
`Affine2`, `Isometry2d` and `Transform2d` are always native.
Use `into_physics` and `from_physics` for those aliases; they copy coordinates
without changing units. `math::point` and `math::project` convert units.

```rust
use pipit_physics::{FixedMotion, FixedVelocity, Step, math::{Transform2d, Vec2}};

let mut body = FixedMotion::new(Vec2::Y.into_physics());
let mut speed = FixedVelocity::linear(Vec2::X.into_physics());
body.integrate(&mut speed, Step::SECOND);
let mut pose = Transform2d::from_xyz(0.0, 0.0, 5.0);
body.publish_native(&mut pose);
assert_eq!(pose.translation, Vec2::ONE.extend(5.0));
```

## Capabilities

- **Q12.20 fixed-point arithmetic**: `ONE` (`1 << 20 = 1,048,576`), `raw`,
  `world`, `point`, `project`, `narrow`, `mul`, `lerp`, `rate`, `speed`, and
  `scaled`. World coordinates within `±16` project losslessly to `f32`.
- **Substep time & fixed-step clock**: `Step` (1/60 s = 1,000,000 integer
  substeps), `FixedClock` (60 Hz frame-rate-independent accumulator backed by
  Kani-verified `pipit-core::clock`), and `Fraction` (exact rational `[0, 1]`
  contact time with `Step::after` remaining duration).
- **Carry-conserving motion**: `FixedMotion` stores integer coordinates plus
  signed per-axis and gravity integration remainders so slow motion never
  drifts and reverse travel cancels cleanly across saves.
- **Exact swept & overlap collision**: `Hitbox`, `Bounds`, `Segment::clip`,
  `Segment::surface`, `sweep_distance`, `overlaps`, `segment_fraction`,
  `segment_hit`, `first_sweep_hit` and `iter_overlaps`.

## Timers without motion

The native host decrements timers placed in `PhysicsWorld::countdowns` once per tick.
For manually managed timers, attach `FixedTimer::new(Step::SECOND)` to an entity for a countdown or start
with `FixedTimer::default()` for elapsed time. In your own tick system, call
`timer.spend(step)` or `timer.advance(step)` once per simulation step. Both
return the updated `Step`; the plugin never ticks timers implicitly. To accept
an externally edited seconds value, call `timer.sync(seconds)` before ticking.
An unchanged float projection preserves the exact substep count.

Existing saves need no migration. `FixedMotion` still serializes `position`,
`carry`, `gravity`, `vertical_rate` (defaults to zero when absent), `lifetime`
and `age` in order. The last two fields remain scalar substep counts. The
legacy methods delegate to those independent timers: `lifetime(seconds)`
syncs before `spend`, while `advance_age` syncs its input itself. Keep those
methods for old snapshots; do not also tick a standalone timer for the same
value. New schemas can store `FixedTimer` directly and check `is_valid()`
after deserialization.

## Formal verification

Core integer primitives (`pipit_core::clock` and `pipit_core::fixed`) have zero
external dependencies and are formally verified with Kani:

- `clock::frame_credit` & `clock::elapsed_subsec_bounds_and_exact_seconds`:
  bounded catch-up steps, exact 50 ms / 1 s alignment, and sub-second nanosecond bounds.
- `fixed::carry_conservation` & `fixed::split_full_width_extremes`:
  carry-conserving production `integrate` reconstruction (small-domain symbolic +
  saturation extremes) and full-width `i64` `split` / `narrow_residual` bounds.
- `fixed::contact_fraction` & `fixed::crossing_and_compare_order`:
  Minkowski-expanded `Segment::clip`, `crossing`, and exact rational `compare` ordering.
- `fixed::rational_interpolation_full_width_safety`,
  `fixed::rational_interpolation_unit_num_bounds`,
  `fixed::rational_interpolation_fixed_span_bounds`, and
  `fixed::rational_remaining_after_full_width_safety`:
  full-width symbolic safety over unconstrained `i32` / `i64` / `u32` inputs
  (no panic, no arithmetic overflow, no division by zero), exact endpoint behavior
  (`den == 0`, `num == 0`, `num >= den`, `ticks <= 0`) with large-denominator
  interior reachability covers, and 1D full-width `interpolate` bounds (`num == 1`
  across full-width `start`/`end`/`den`, and representative spans `1`, `2`,
  `1 << 31` across full-width `num`/`den`).
- `fixed::rational_interpolation_bounds` & `fixed::rational_remaining_after`:
  strict forward/reverse interior `interpolate` bounds and wide-integer / `u128`
  Euclidean quotient-remainder equivalence for `remaining_after`. Because CBMC's
  `QF_AUFBV` backend bit-blasts symbolic bit-vector multiplication and division,
  general two-variable interior rational bounds and quotient-remainder
  equivalence are proved over bounded symbolic rational domains (`interpolate`:
  full-width `i32` endpoints with `den` in `2..=33`; `remaining_after`: `ticks`
  in `1..=4096` with `den` in `2..=9`) together with extreme-value witnesses at
  `i32::MIN..=i32::MAX`, `i64::MAX`, and `u32::MAX` (including `u128` Euclidean
  quotient-remainder verification for `remaining_after`).
- `fixed::q12_20_mul_bounds` & `fixed::q12_20_lerp_bounds`:
  full-width `narrow`, general Q12.20 `mul`, and general `lerp` wide-integer
  saturating semantics.

## License

Licensed under [MITNC-1.0](LICENSE).
