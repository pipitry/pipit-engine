# pipit-ecs

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-ecs)

`pipit-ecs` stores components in typed columns and runs systems in a predictable order.

- Use `Table` for fixed tuples or `World` for components that come and go.
- Borrow columns for bulk updates and keep generational handles for identity.
- Register systems by phase and defer structural edits with `Commands`.

## Cargo.toml

```toml
[dependencies]
pipit-ecs = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — all storage and scheduling APIs, standard library only. |

## Move a row of components

```rust
use pipit_ecs::Table;

let mut bodies = Table::<(i32, i32)>::with_capacity(8);
let id = bodies.spawn((2, 3));
let (_, (positions, speeds)) = bodies.view_mut();
for (x, dx) in positions.iter_mut().zip(speeds) {
    *x += *dx;
}
assert_eq!(bodies.despawn(id), Some((5, 3)));
assert!(!bodies.contains(id));
```

Removal moves the last row into the gap. Keep the handle, not the row index. See [identity and ordering](https://github.com/pipitry/pipit-engine/blob/main/docs/simulation.md).

## Compile-time boundaries

A table handle carries the tuple type:

```compile_fail,E0308
use pipit_ecs::Table;
let mut a = Table::<(u32, i32)>::new();
let b = Table::<(i32, u32)>::new();
let id = a.spawn((1, 2));
b.get(id);
```

Finish using a borrowed column before changing table structure:

```compile_fail,E0499
use pipit_ecs::Table;
let mut t = Table::<(u32,)>::new();
let id = t.spawn((1,));
let (_, (values,)) = t.view_mut();
t.despawn(id);
values[0] = 2;
```

All systems in one schedule must agree on the world type:

```compile_fail,E0308
use pipit_ecs::Schedule;
fn step(_: &mut u64) -> Result<(), ()> { Ok(()) }
let mut schedule = Schedule::<_, u32, ()>::new([0]).unwrap();
schedule.add_system(0, "step", step).unwrap();
```

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
