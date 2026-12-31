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

With `gpu` enabled, keep the loop inside `GraphicsDevice::with`. The initial
program and driver determine the common format; subsequent programs must support
it. Use [independent shader layouts](shaders.md). Create and release resource
IDs outside a frame. A released ID cannot be recycled by the host or transferred
to another device. Use `with_compute` for a compute-only session.

- Upload before reading. Initialize a color attachment with a full upload or
  `Clear`; clearing affects the entire attachment. `Load` requires initialized
  contents. Never sample a target while writing it in the same pass.
- A sampled image pairs a texture with a sampler. A storage texture does not.
  Query device capabilities before allocating. BC7 and ASTC 4×4 take 16 bytes
  per block, including partial edge blocks. For texture registry updates, keep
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
before `Present`. Claim the window through `GraphicsDevice::claim_window`.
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
captures. Use the issuing submitter's `poll` and collect results with
`captures.remove(id)`. A presentation failure does not erase an earlier scene
submission. Receipts and submission numbers are local to a device.

Graphics allows two commands in flight. With `with_transfer_limits`, choose
`1 ≤ baseline ≤ max_bytes ≤ 1 GiB`. Count 512-byte alignment between upload
slices. Oversized writes use transient segments that retire with their fence;
a single write is not split. `with` uses one fixed size for both limits.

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
