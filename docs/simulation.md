# Simulation, scheduling and replay

## Choosing the boundary

Use `pipit-core` for time and arithmetic, `pipit-ecs` for component storage,
and `pipit-headless` to drive a schedule. The [facade](../crates/pipit-engine/README.md)
re-exports all three by default: `pipit_core`, `headless::ecs` and `headless`.
Its `ecs` feature adds the shorter `pipit_engine::ecs` path. `full-core` and
`full-extensions` are independent. Neither selects a native device or pulls in
every feature of its member crates.

The core has no upward edges. Extension helpers belong to a family; a dependency
on another family must appear in the owner's `requires_extensions`. Both the
package and family graphs must be acyclic, including optional and target-specific
edges. The auditor and Kani share the [architecture model](../crates/pipit-core/src/arch_contract.rs).
The model checks boundary rules, not arbitrary game logic, the drivers or a
platform's timing. Use `just gate closure` to check resolved feature combinations.

## One host poll

1. Collect events in order and pass an absolute monotonic `Duration` to
   `EngineRunner::advance`. Use the same origin as the constructor. A reversed
   timestamp changes nothing. Do not feed this API a per-frame delta.
2. The runner carries fractional tick credit at 60 Hz. Each active interval is
   capped at 800 ms (48 ticks); excess time is discarded. Entering, leaving and
   staying in a frozen mode exclude that interval but keep fractional credit.
3. Every tick runs a complete `Schedule`. Phases follow declaration order,
   systems within a phase follow registration order, and writes are immediately
   visible. On failure earlier writes remain. Repair the world, call `recover`
   and resend any required event. The next valid call reanchors time rather
   than replaying the unfinished batch.
4. Return accurate feedback from the draw callback. Only `Presented` clears
   demand. `SubmittedInvisible` and `NotSubmitted` trigger one second of
   backoff; use `SurfaceRestored` only after actual recovery. No callback means
   `feedback() == None`. Wait until the earliest absolute `next_wake()` or an
   external event, taking [audio deadlines](audio.md) into account.

| Policy | Simulation | Without an external draw request |
| --- | --- | --- |
| `Continuous` | Running | Draw on start or after a batch of ticks |
| `Reactive` | Running | No automatic draw |
| `StaticSleep` | Frozen | Sleep while clean |
| `OccludedThrottle` | Frozen | Probe initially, then at most once per second |

## Identity and order

Use `Table<B>` for a fixed tuple of one to eight components. A table owns its
handles. Deletion swaps in the last row, so a row number cannot identify an
entity. For dynamic composition use `World`: sparse queries follow the first
column's dense order. Optional trailing components can be missing. A repeated
mutable component type is an error, not an empty intersection.

Applying a command buffer activates **all** reservations in its world before
running that buffer's commands in order. A foreign world rejects the buffer.
Advance the change tick explicitly to distinguish writes. A tracked `Mut` marks
a change on mutable dereference. Rotate removals separately; update messages
once per host frame, not once per catch-up tick. Each reader needs a cursor.

```rust
use pipit_ecs::{MessageCursor, ScopeId, World};

struct Distance(i32);
struct Speed(i32);
let mut world = World::new();
let mut queue = world.commands();
let id = queue.spawn_empty().unwrap();
queue.insert(id, Distance(4));
queue.insert(id, Speed(2));
assert!(!world.is_alive(id));
assert!(queue.apply(&mut world));

let since = world.change_tick();
world.advance_tick();
world.query2_mut::<Distance, Speed>().unwrap().for_each(|(_, mut d, s)| {
    d.0 += s.0;
    assert!(d.is_changed(since));
    assert!(!s.is_changed(since));
});
assert_eq!(world.get::<Distance>(id).unwrap().0, 6);

let scope = ScopeId(1);
world.register_scoped_messages::<i32>(scope);
let mut cursor = MessageCursor::new();
world.send_message(6);
world.update_all_messages();
assert!(cursor.read(world.messages::<i32>().unwrap()).copied().eq([6]));
world.clear_scope(scope);
assert_eq!(world.send_message(7), 1);
assert!(cursor.read(world.messages().unwrap()).copied().eq([7]));
```

## Replaying motion

Record stable application IDs, ordered inputs, seeds and the exact tick sequence,
not process-local handles or wall time. `pipit-physics` uses Q12.20 coordinates
and 1,000,000 substeps per tick. Preserve the signed motion and gravity carries
across saves. Use rational contact fractions to compute the part of a step
remaining after a swept collision. Project to floating point for presentation:

```rust
use pipit_physics::{FixedMotion, FixedVelocity, Step, math::{Transform2d, Vec2}};

let mut body = FixedMotion::new(Vec2::Y.into_physics());
let mut speed = FixedVelocity::linear(Vec2::X.into_physics());
body.integrate(&mut speed, Step::SECOND);
let mut pose = Transform2d::from_xyz(0.0, 0.0, 5.0);
body.publish_native(&mut pose);
assert_eq!(pose.translation, Vec2::ONE.extend(5.0));
```

Animation snapshots contain pending events and the playback queue; restore both
before advancing again. For event routing, a successful `pipit-flow` transition
is visible to later rows in the same dispatch. A budget limits work, not side
effects. Stage changes yourself when a group of actions must commit together.
