# Audio without a busy loop

`pipit-sdl::audio` provides a borrowed mixer and a queue pump. `pipit-audio`
adds playback settings, shared clips, buses and buffered supply. Default builds
open no devices. For tests and probes always use `SDL_AUDIO_DRIVER=dummy`.

## Mixer and queue contract

Use finite 48 kHz stereo `f32` samples. All offsets, durations below and queue
levels count **frames**, not bytes or individual channel samples. A borrowed
clip must outlive its voice. A paused or zero-gain voice retains its position
and slot. The mixer clamps channels and returns the valid prefix of the last
block. A retired voice ID cannot control a replacement voice.

Call `Pump::tick` on the queue owner. Each call offers at most one block of 256
frames. Continue prefilling on a positive return, yield on zero and schedule
another visit while the mixer is playing or the pump is not idle. A custom
`BlockSource` must not commit a preview until `advance`.

| State | Host-visible behavior |
| --- | --- |
| `Discard` | Pause and clear unreliable queued data after creation, reopening or failure. |
| `Stream` | At 512 frames or fewer, accept up to one block, reaching at most 768. Backpressure does not advance voices. |
| `Drain` | Flush once when demand ends. Wait for the input queue to empty before pausing. New accepted audio resumes streaming. |
| `Idle` | Remain paused without demand. A silent block may be skipped; this path does not promise sample-accurate silence. |

An error returns the pump to `Discard`. Already accepted audio is not rewound.
A stalled device requires an explicit discard or reopen. An empty input queue
does not mean the physical speaker has finished playing.

## Shared clips and buses

Load `AudioClip` values into a `ClipBank` outside the playback loop. Removing a
clip invalidates its ID, not references held by active voices. `play_looped`
plays the intro once and repeats the half-open loop range. Keep IDs local to
the bank or service that issued them.

`Master` multiplies the voice and child bus gains. `Sfx` shares the `Effects`
budget. Bus limits affect new admissions only; muted and paused voices still
count. `fade_bus` changes user gain, whereas `duck_bus` independently attenuates
it. Use 12,000 accepted frames for a quarter second. Focus loss freezes playback,
not already queued output: discard the tail on the owner thread when necessary.

## Decoding and scheduling

With `vorbis`, `AudioClip::from_vorbis` accepts single logical mono or stereo
streams at 8–96 kHz. Trim counts source frames. The decoder duplicates mono and
resamples to 48 kHz. For longer streams use `MusicDecoder`: list the intro and
loop segments in order. The final segment repeats without an automatic crossfade.

Refill the producer on a worker before playback and incrementally thereafter.
Size the ring for decode jitter plus the watermark. A shortage holds the music
cursor while other voices continue. On error or producer drop, published frames
drain before retirement. Replace the stream to seek or restart.

For sample-timed silence use `supply::BufferedOutput` instead of the small pump.
The default high watermark is 3,072 frames (64 ms) with 1,536 in reserve. Call
`feed` again at **call start** plus `wake_after` or the visual deadline, whichever
comes first. A missing deadline means wait for an external control event. Keep
the reserve above the device period plus scheduling jitter.
