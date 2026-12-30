# pipit-playback

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-playback)

`pipit-playback` defines the serializable data exchanged by animation players, event consumers and save systems.

- Represent one-shot and looping animations.
- Keep precise event times, custom payloads and optional audio cues.
- Save the queue, pending events, playback speed and attachment choices.

## Cargo.toml

```toml
[dependencies]
pipit-playback = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — all event and snapshot types with Serde support. |

## React to a completed clip

```rust
use pipit_playback::{PlayMode, PlaybackEvent};

let pending = PlaybackEvent::Completed {
    animation: "jump".into(),
    looping: false,
};
let mut queue = vec![("idle", PlayMode::Loop)];
if matches!(pending, PlaybackEvent::Completed { looping: false, .. }) {
    assert_eq!(queue.pop(), Some(("idle".into(), PlayMode::Loop)));
}
```

The host advances time and applies events. Restoring `PlaybackSnapshotData` does not load assets, play a sound or submit a draw.

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
