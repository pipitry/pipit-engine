# pipit-audio

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-audio)

`pipit-audio` mixes a bounded number of voices and supplies audio only when the output queue needs it.

- Mix borrowed 48 kHz stereo PCM into a caller-owned block.
- Control shared clips with bus limits, fades, looping and ducking.
- Feed a host queue or opt into an SDL3 playback stream.

## Cargo.toml

```toml
[dependencies]
pipit-audio = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — CPU mixer, playback settings, service and supply APIs. |
| `sdl` | SDL3 audio stream via `pipit-sdl/audio`. |
| `vorbis` | Vorbis decoding with `lewton`; no device required. |

## Mix four frames in memory

```rust
use pipit_audio::{BLOCK, Mixer, PlaybackSettings, Volume};

let pcm = [[0.5, -0.5]; 4];
let mut mixer = Mixer::<1>::default();
PlaybackSettings::default().with_volume(Volume::Linear(0.5))
    .play(&mut mixer, &pcm).unwrap();
let mut block = [[0.0; 2]; BLOCK];
assert_eq!(mixer.mix(&mut block), 4);
assert_eq!(block[0], [0.25, -0.25]);
```

The mixer borrows the input clip. Keep it alive while a voice can read it. Submit only the returned prefix. See [queue pressure and recovery](https://github.com/pipitry/pipit-engine/blob/main/docs/audio.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
