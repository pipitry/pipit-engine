# Native setup and window lifecycle

The CPU path does not link SDL. Install the target's SDL3 development headers
and libraries when enabling `pipit-sdl/gpu`, `audio` or `window`. `full` selects
all three. The facade's `native` also enables 2D submission, but only forwards
native features to optional modules you selected. The [native window example](../crates/pipit-engine/examples/native_window.rs)
uses that combination. The host owns the event loop.

| Target | Build configuration |
| --- | --- |
| macOS | Native builds can find SDL3 through pkg-config or Homebrew. Install `sdl3` and, only for native font rasterization, `sdl3_ttf`. |
| Linux | Install SDL3 development files in the compiler and linker search paths or set the directories below. |
| Windows | Use MSVC C++ build tools and a matching SDL3 SDK. Make its import library available at link time and its DLL available at runtime. |
| Cross-compilation | Use a target C compiler, linker and SDK. Do not pass host library paths. |

For `pipit-sdl`, set `SDL3_INCLUDE_DIR` to the directory containing `SDL3/SDL.h`
and `SDL3_LIB_DIR` to the library directory. The bridge targets SDL 3.4.22 APIs.
Android native surface leases require both headers and runtime SDL 3.4.22 or
newer: a stale window property cannot safely be retained on older runtimes.
For `pipit-ui/ttf` use `SDL3_DIR` and `SDL3_TTF_DIR` **prefixes** with `include`
and `lib` subdirectories. The font bridge checks SDL3_ttf **3.2.2** headers and
runtime. UI GPU support does not require the font library.

After [checkout setup](README.md#working-from-a-checkout), check the bridges without creating devices:

```sh
cargo check --locked -p pipit-engine --all-targets --all-features
cargo check --locked -p pipit-ui --all-targets --features sdl,ttf
```

## SDL window with wgpu

The [wgpu window example](../crates/pipit-engine/examples/wgpu_window.rs) uses
a paused dummy stream and renders one frame. It does not claim the SDL GPU.

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo run --locked -p pipit-engine --no-default-features --features wgpu-native --example wgpu_window
python3 scripts/surface-smoke.py
```

Keep the exclusive `Window::native_surface()` lease alive outside
`GraphicsDevice::with_surface`. Use `target.host()` for events and resize;
`WindowHost::drawable_size` reports zero while drawing is suspended. Drop the
target and renew the lease if Android replaces the native window. Do not share
a window between graphics devices. The facade's `native,wgpu` combination
compiles both drivers; it does not switch a live session.

## Ownership and input

Create and drop video and audio owners on the SDL main thread. On Apple platforms
this must be the process main thread. SDL windows and SDL offscreen sessions share video
ownership. Audio is counted separately. Pipit balances its own subsystem references;
the host must not call `SDL_Quit` until all sessions have ended. Offscreen SDL GPU work still requires video initialization.
The standalone wgpu backend needs a native adapter but no SDL initialization.

- `Window::poll` consumes the process SDL event queue. Do not run a second SDL
  pump. Copy text before the next poll. Once the GPU claims a window, use the
  claim to poll events, update IME state or request a logical resize.
- `set_logical_size` only requests a size. Query `metrics()` and use the actual
  pixel dimensions after `Resized` or `PixelSize`. Convert logical input to
  pixels per axis, not by assuming the requested size or uniform scale.
- Call `InputSnapshot::begin_frame` once, then reduce ordered events. Ignore
  synthetic touch mouse duplicates. Focus loss clears held input, contacts and
  composition. Wheel and committed text accumulate for one frame. Check
  `overflowed()` and persist stable key names rather than scancodes.
- `HostClock::advance` takes a delta; `advance_to` takes an absolute timestamp.
  Apply virtual speed or pause once, then let the simulation own fixed steps.

```rust
use pipit_sdl::window::{Event, Metrics, Wake, WindowState};
let size = Metrics { logical: [320, 200], pixels: [640, 400], scale: 2. };
let mut state = WindowState::new(size, true, false);
state.presented();
assert_eq!(state.wake(false), Wake::Wait);
state.reduce(&Event::Background(true));
assert_eq!(state.wake(true), Wake::Pause);
```

## Android and files

Enable `window`. In the final `cdylib` root invoke `pipit_sdl::android_main!(run);`
once, with `run: fn() -> i32`. Let [SDLActivity](https://github.com/libsdl-org/SDL/blob/release-3.4.22/docs/README-android.md)
initialize JNI and invoke `SDL_main` on SDLThread. Do not add another entry point
or call `SDL_SetMainReady`. Keep pumping events during surface replacement,
skip zero-sized frames, and recheck metrics when the surface returns. Target
Vulkan 1.1 / SPIR-V 1.3 without assuming optional device features.

`platform::open_asset` accepts UTF-8 relative keys separated by forward slashes.
The lexical check rejects empty, dot and parent components, backslashes, colons,
NUL, reserved device names and trailing spaces or dots. It does not isolate
symlinks. Only pass trusted absolute paths to `open_read`. Android checks internal
storage **before** APK assets, so a local file can shadow a packaged one. Store
seekable packs uncompressed in the APK. Use `android_internal_storage_path` for
private files; other targets return `Unsupported`.

Each `IoReader` owns a separate read/seek cursor. Move it to a worker rather
than sharing it concurrently. Keep content immutable. A partial read can defer
an error to the next nonempty read; seeking does not clear that error. See
[asset source contracts](assets.md) for catalog and cache lifetimes.
