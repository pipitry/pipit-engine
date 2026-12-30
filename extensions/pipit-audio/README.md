# pipit-audio

By default the crate provides pure Rust controls and the [bounded mixer and
four-state pump](../../crates/pipit-sdl/README.md). `PlaybackSettings::play` converts
the optional start time to 48 kHz stereo frames and validates `Volume` before
reserving a slot. Direct `Mixer::play` and `set_volume` use validated `Gain`.
Use `Pump::new` with a host `Queue`, or enable `sdl` and open `Pump<Stream>`
on the main thread. Neither mode requires Bevy or rodio.

## Shared PCM service

`service::AudioClip::new` accepts nonempty finite stereo `Arc<[Frame]>` at
`RATE` (48 kHz). Load clips into a `ClipBank` outside the playback loop.
`AudioService::<N>::default()` reserves N voices. `play` plays the whole clip;
`play_looped` plays the intro once and repeats `[start_frame, end_frame)` or
the whole clip if no loop was specified. Removing a clip invalidates its ID,
not the strong references of existing voices. IDs never transfer across banks
or service instances, even after slot reuse.

`Master` multiplies each child bus (`Music`, `Effects`, `Ui`, `Voice`) and the voice gain.
`Sfx` routes to `Effects`, including its mute and admission budget. `set_bus_limit`
limits new playbacks only; the master limit includes all routes. For example,
reserve a pool of 34, then cap effects at 24 and UI at 8. `fade_bus` changes user
gain linearly; `duck_bus` adds independent attenuation (1 releases it). Durations
are in accepted output frames, e.g. 12,000 for a quarter second. `set_focused(false)`
freezes the service, preserving explicit pauses. Discard queued tails on the owner
thread for immediate silence; `stop_all` invalidates all handles on device reset.
A voice routed directly to `Master` receives that gain only once. Muting, zero
gain and pause freeze the cursor. They still count toward `active_voices()`.
`seek` accepts input frames strictly before the playback end. `mix` returns
the valid prefix of one block and clears its remainder.

For queued output, keep one `Pump::new(queue)` (or `Pump::open()` with `sdl`)
and call `service.pump(&mut pump)` on the producer thread. It uses the same
statically dispatched, two-phase `BlockSource` path as the borrowed mixer:
backpressure and failed puts never consume playbacks. Keep ticking until the
pump drains after `stop_all`; use `pump.discard()` to discard queued audio.

## Optional Vorbis

`vorbis` enables the pure Rust decoder, not the device or legacy host. Use
`AudioClip::from_vorbis(bytes, trim)` for mono/stereo short sounds (8–96 kHz,
maximum ten minutes). `trim` is an optional positive count of source frames,
never interleaved samples. Otherwise the Ogg end granule determines the length.
Linear interpolation at 48 kHz yields `ceil(source_frames * 48000 / rate)`
stereo frames; mono is duplicated. Use single logical streams, not chained files.
Each compressed clip or music segment is limited to 64 MiB, each packet to
1 MiB and 64 pages. Even for a short trim, framing, page checksums and EOS
are checked over the whole stream; unused audio is not fully PCM-decoded.

For music, create one `vorbis::VorbisSegment::new(Arc<[u8]>, trim)` per part.
`MusicDecoder::new(vec![intro, tail], 8192)` returns `(producer, stream)`.
Play the list once, then repeat its final segment. A shared integer clock and
one-sample lookahead interpolate across rate, packet and loop boundaries. Use
material authored for a continuous join: there is no synthetic crossfade.

1. On a worker, call `producer.refill(producer.capacity())` before handing the
   stream to `service.play_music(stream)`. Refill incrementally on the worker,
   e.g. `refill(2048)` every 20 ms while `connected()`. Refill may allocate
   codec packets; size the ring for decode jitter plus the output watermark.
   Report a decode error to the host. On error or producer drop, the consumer
   drains published frames (including a short tail) and retires the voice.
   To restart or seek,
   replace the stream, not its shared ring contents.
2. The consumer never waits for a packet. A shortage holds the music cursor
   while other voices mix normally. An accepted preview releases exactly its
   frames to the producer. The fixed ring (256 to 480,000 frames, 8 bytes per
   frame) is separate from compressed segments and decoder packet scratch.
3. On the SDL main thread, use `supply::BufferedOutput::open(Default::default())`
   instead of the fixed 768-frame pump, or `BufferedOutput::new(queue, policy)`
   for another endpoint. Call `output.feed(&mut service)` and schedule the next visit from
   **call start** plus `wake_after`, taking the earlier of this and the visual
   deadline. `None` means idle until an external playback/control event.
   Default watermarks are 3,072 frames (64 ms) with 1,536 in reserve. Set the
   reserve above the device period plus scheduling jitter. Never block the
   owner for an entire static-frame sleep. Unlike `Pump`, this path submits
   silent PCM too, preserving sample timing within a track.

## Validation

Run `cargo test --locked -p pipit-audio` for the pure pump and add `--features vorbis` for decoding. `sdl` is the opt-in device adapter. No device is necessary for queue tests.
