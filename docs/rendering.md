# From a 2D scene to a presented frame

## Cameras and batches

`pipit_2d::native` is available without SDL. World Y points up; logical screen
and physical target coordinates start at the top left. A camera maps its
world position to the viewport center. The logical `Area` controls projection;
`Viewport` and scissor are measured in target pixels. A smaller viewport remaps
the projection. Use a scissor to crop without changing it. Right and bottom
bounds are exclusive. Targets are 1–16384 pixels per axis, subject to device limits.

1. After editing parents, visibility or local transforms, call `SceneGraph::propagate`.
   Nonuniform parent scaling plus rotation can produce shear. Retain the global
   matrix when `decompose()` returns `None`.
2. Prepare sprites with one `Scene2dBatcher` per persistent instance buffer.
   Order is layer, depth, then input index. Only adjacent draws with compatible
   texture, blend, viewport and clip merge. A fully clipped instance emits nothing.
3. Use linear straight RGBA with `with_tint`. Only write premultiplied values
   directly to the instance color. The quad instance and uniform are each 80
   bytes. Keep integer tags as bit patterns, not numeric float conversions.
4. Initialize new buffers in full. `upload()` describes the active prefix;
   call `invalidate_upload()` if an upload fails, is skipped or the buffer is
   lost. A clean instance stream says nothing about textures, uniforms or redraw.

## Device session

Enable `gpu` in 2D, UI or particles for backend-independent submission. The
host supplies a `pipit_gpu::GpuDevice`; only window submission requires
`PresentDevice`. Keep the SDL loop inside `GraphicsDevice::with`: the bootstrap
program fixes the format. wgpu can instead choose per program using `formats()`.
The `sdl` feature preserves each original module path and concrete SDL callbacks.
Use [independent shader layouts](shaders.md). Create and release resource
IDs outside a frame. A released ID cannot be recycled by the host or transferred
to another device. Use `with_compute` for a compute-only session.

- Upload before reading. Initialize a color attachment with a full upload or
  `Clear`; clearing affects the entire attachment. `Load` requires initialized
  contents. Never sample a target while writing it in the same pass.
- A sampled image pairs a texture with a sampler. A storage texture does not.
  Query device capabilities before allocating. BC7 and ASTC 4×4 take 16 bytes
  per block, including partial edge blocks. A format-level sampling query does
  not guarantee a given extent. `Submitter::texture` checks the complete
  descriptor and validates the original payload even when using RGBA fallback.
  For 37×29 the lengths are 1,280 compressed and 4,292 decoded bytes.
  For texture registry updates, keep
  the upload ticket and acknowledge it only after the matching upload succeeds.
- Bind resources in `Layout::bindings()` order. Uniforms must match the block
  size exactly (up to 16 KiB). Storage bindings in the named resource API must
  cover the entire buffer. A readback range, by contrast, is a byte interval.
  Upload the entire index buffer; validation uses its maximum index, including
  padding. The host is responsible for shader index bounds.
- Four-sample color needs a matching single-sample resolve target. Sample or
  capture only the resolved color. With reversed depth use `GreaterEqual` and
  clear to zero. Keep transparent draws from writing depth. Clip-space depth
  must satisfy `0 <= z <= w` even when testing is disabled. Geometry beyond
  either plane is clipped, not clamped to the nearest plane.

## Submission and recovery

A 2D command list starts with uploads and compute, then optionally encloses
ordered quad, mesh or custom draws in `Begin` and `Resolve`. Queue captures
before `Present`. Call `submit_offscreen` without a window. For presentation,
use SDL `GraphicsDevice::claim_window` or a [hosted wgpu surface](native.md#sdl-window-with-wgpu).
The swapchain is write-only; capture the source, not the drawable. Change the
camera generation and clear before reusing a target with different dimensions,
formats, sample count, depth or compositing space.

| Result | What the host can infer |
| --- | --- |
| `Idle` | No work was submitted. |
| `OffscreenSubmitted` | A fence was obtained. The GPU may still be working; nothing was necessarily displayed. |
| `SwapchainUnavailable` | Keep the frame dirty and wait for recovery or a retry deadline. |
| `Presented` | Swapchain work was submitted. Call `WindowState::presented()`; this does not prove scanout. |

Keep each capture receipt. `poll_gpu` updates completion but does not map
captures. `poll(receipt, false)` may see the fence before mapping is ready.
Advance **each** outstanding receipt while `captures_pending()` is true; a
single receipt cannot drain a different submission. `poll(receipt, true)`
waits for both stages. Collect results with `captures.remove(id)`. A presentation failure does not erase an earlier scene
submission. Receipts and submission numbers are local to a device.

Graphics allows two commands in flight. With `with_transfer_limits`, choose
`1 ≤ baseline ≤ max_bytes ≤ 1 GiB`. Count 512-byte alignment between upload
slices. Oversized writes use transient segments that retire with their fence;
a single write is not split. `with` uses one fixed size for both limits.
Reserved capture slots do not count against the upload or synchronous download
limit. On wgpu, `DeviceConfig::staging` also caps physical upload bytes per flight
and readback bytes per device, including row padding. The wgpu convenience
constructors (`with`, `with_transfer_limits` and `with_compute`) use the default
`StagingLimits` physical upload cap of **128 MiB per flight**, including the
aligned baseline, transient uploads and compact uniform data. Raising the logical
transfer limit does not raise this cap. For larger physical uploads, use
`GraphicsDevice::with_config` and explicitly set `config.staging.upload_bytes`.

If cancellation succeeds, recording errors roll back pending state. A failed
cancel or missing fence instead makes encoded writes uncertain. Stop submitting,
call `recover()` and fully reinitialize affected buffers and targets. Recovery
restores queue safety, not the old pixels. Never cancel a consumed command twice.

## Compute paths

`Kernel::parse` and `Offscreen` implement the narrow one-input, one-output
`float4` path (slot zero, 16-byte stride, local size `[X, 1, 1]` with X from 1 to
128). Allocate 1–8 frames of 1–65536 elements each, in whole groups, at most
65535 groups. Empty input is idle. A full ring returns `Error::Full`; read the
oldest result with `try_read` or `wait_read` rather than overwriting it.

For general bindings, `ComputeKernel` accepts up to 256 threads per group with
axis limits of 256, 256 and 64. Dispatch counts are **groups**, not threads.
Supply one `WriteTextureFormat` per writable texture (R8 or RGBA8 UNORM).
The package does not encode those formats. End each pass before the next one
consumes its output. No CPU readback is needed between passes.

## Metal parity

After [setup](README.md#working-from-a-checkout), install SDL3 and the
[offline shader tools](shaders.md). On Apple Silicon, run `just gpu-parity`.
The [driver](../scripts/gpu-parity.py) builds an independent downstream host
with Cargo (or `PIPIT_CARGO`) and writes `target/gpu-conformance/report.txt`.
It asserts Metal and the forced format, checks CPU references and compares all
three pairs of SDL MSL, wgpu WGSL and wgpu SPIR-V outputs. A missing capability
or mismatched case fails the command. No display, font files or real audio needed.

| Cases | Pixel or byte contract |
| --- | --- |
| G01–G12 | RGBA8/R8 clears, Load, 256-byte and 6-byte readbacks exact. Six blends within one byte per channel; Add/Subtract use squared source alpha. |
| G13–G38 | D32 reverse-Z, near/far clip, 4× resolve and stored attachments exact. 7×5 gradient/checkerboard LODs 0–2 before and after a 3×1 patch: within one byte between backends and two of the linear CPU reference. BC7 and ASTC 4×4 exact. |
| G39–G45 | Ordered 44/7, sampleGrid 2×4 output and surrounding sentinel, IDs, colors and typed R8/RGBA8 writes byte-exact. |
| G46–G55 | Camera spaces, encoded storage, asymmetric UVs, rotation, compressed edges, instancing and compute-to-draw capture exact. |
| G56–G72 | UI shapes, shadows, gradient, glyphs and transformed clips within one byte. Canvas order, miters and fractional slices exact. |
| G73–G80 | Particle blends and local ballistic curves within one byte; world ballistic motion exact. CPU geometry checked within 0.001. |

The [host source](../scripts/gpu-parity/main.rs) also exercises mixed legacy
and WGSL packages on an Auto device and checks canonical shader evidence.
