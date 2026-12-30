# pipit-window

The default host is pure Rust. `WindowHostSettings::mode` selects the update
policy from `WindowState::focused()`. Feed `Event` to `WindowState::reduce`:
touch-generated mouse duplicates are ignored without waking, and focus loss
clears held keys, mouse buttons, touches and IME state. See the [event and
wake contracts](../pipit-sdl/README.md).

- `sdl` adds `Window` and `Surface` on the main thread, without Bevy or winit.

## Frame input and time (no feature required)

Call `input::InputSnapshot::begin_frame` once, then `reduce(&event)` for each
ordered event. `pressed`, `just_pressed` and `just_released` take either a
`KeyCode` or a `MouseButton`. Loss releases held inputs, contacts, hover and
composition immediately. Both focus edges may be true even with final focus.
Physical cursor coordinates use the current pixel/logical size ratio per axis.
Wheel deltas and committed UTF-8 accumulate until the next `begin_frame`.
Check `overflowed()` for rejected updates (512 held pairs, 32 contacts,
1024 bytes each of preedit and commits). The snapshot borrows event strings;
creating those strings in a platform event pump is outside the allocation probe.

Persist `as_stable_name()` and parse with `from_stable_name()`, never persist
scancodes. Examples: `KeyQ`, `Digit7`, `ShiftRight`, `Left`, `Other(9)`.
Custom button names have canonical decimal IDs with no leading zeros.

`clock::HostClock::advance` takes a raw `Duration`. `Real` passes it through,
`Virtual` applies pause, speed and a final frame cap (default 250 ms), and
`Manual(step)` yields one explicit virtual step per positive tick. For absolute
timestamps use `advance_to` instead. Zero or regressing time never counts a
frame. The host reports deltas; only the simulation owns a fixed-step accumulator.

## Validation

Use `cargo test --locked -p pipit-window --no-default-features` to exercise the event reducer, input snapshots and timing. Check `--features sdl` separately on a host with SDL3 installed. Platform lifecycle and IME integration still require device tests.

## License

Licensed under [MITNC-1.0](LICENSE).
