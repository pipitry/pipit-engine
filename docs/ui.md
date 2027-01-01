# Retained UI, input and text

## Templates and styles

`pipit-ui` re-exports `UiTemplate`, `sheet!`, `css!` and `ui!`. External HTML
and CSS paths are relative to the caller's Cargo manifest. The default generated
DOM path is `::pipit_ui::dom`. For a renamed dependency set `dom = "alias::dom"`
on the derive attribute or `dom = alias::dom` on the sheet or string CSS macro.
See the [template example](../extensions/pipit-ui/tests/macros.rs).

A `Document` owns generational node IDs. Retain a subtree and patch its nodes
instead of remounting each frame. Animation, style, layout and paint have
separate dirty flags; disposal can be deferred across frames. Inspect
`dom_snapshot()` and `style_trace(node_id)` to distinguish geometry changes from
cascade changes. After asynchronous font replacement call `mark_layout_dirty()`.
With `hot-reload`, active documents check for styles every 250 ms and retain
the last usable sheet on failure.

`kit` includes buttons, sliders, tabs, dialogs, scroll lists and virtual lists.
Validate theme tokens against `CONTRACT`. Use spatial navigation for directional
focus, tree order for Tab and a modal root to constrain focus and pointer routing.

## Input and drawing run at different rates

1. Give `UiRuntime` a document, a rasterizer and atlas dimensions. Register
   named textures with their actual sizes. Edit through `document_mut()`; the
   runtime, not a second `Document::update` call, advances layout.
2. Call `advance(now_ms, surface, &events)` at **every input poll**, including
   skipped draws. Coordinates here are logical. Drain typed actions and consume
   activation records separately. Clear frame events even on skipped frames.
3. Honor `next_wake_ms`. Call `prepare_frame()` only when ready to upload.
   A clean frame can reuse batches. A successful preparation hands off dirty
   atlas data; on upload failure rebuild from `atlas().pixels()`. A failed
   emission does not consume pending writes.
4. Apply uploads before drawing, using `rect()` and the tightly packed bytes
   in each of `rows()`. Do not merge across textures, scissors or visible
   canvas slots. Insert each slot before its indicated batch or after the last
   batch. Skip empty scissors.

For one window with several layers use one `UiStack`. Each `UiSurface` owns its
document, fonts and atlas. Supply **window physical pixels** to the stack, not
logical coordinates or normalized touch positions. Pointer hits run top down by
layer, surface order and ID; draw bottom up. On viewport changes update origin,
physical size, DPI, UI scale and safe area together. Invalid geometry pauses the
layer and cancels gestures. Do not replay press events when re-enabling input.

After `stack.prepare_frame()`, synchronize scene visibility with `prepared.slots()`
before drawing. Slot coordinates are camera-relative. Use the first layer to
initialize the target and `Load` for later layers sharing it. A canvas callback
must restore the correct clipping for its own work; the following UI draw resets
its viewport and scissor.

## Text layout and glyph residency

`FontBook::new` installs the primary face. Add faces and register fallback chains
by family and weight, optionally with a digits face. Nearest weight wins; the
empty family provides the default chain. Same-face neighbors use kerning and
logical letter spacing. Each line shares a baseline based on maximum ascent and
descent. Word wrapping falls back to characters for long words and CJK. This is
not full Unicode shaping: do not rely on bidirectional layout or ligatures.

`layout_world` records keys and geometry, not atlas locations. Re-layout after
changing emitter or scale. To draw world and document text together use
`emit_with_world`, so both participate in the same visible glyph set.

- Begin the frame and pin **all** visible, nontransparent glyph keys before
  `finish_pinning`. Keys contain face, scalar and pixel size. Zero denotes a
  fixed face or logical key before transformation.
- Only then ensure missing R8 glyphs. Empty coverage requires no slot. End the
  frame and resolve UVs again after eviction. Unpinned least-recently-used
  entries can be evicted without moving survivors. `Full` preserves pinned data.
- The atlas is limited to 16384 pixels per axis and 64 MiB total. The dirty
  rectangle encloses all writes since the last handoff. Size-specific glyphs
  include a transparent one-pixel border. Clamp linear samples inside each cell.

For [native fonts](native.md), keep `TtfHost`, fonts and atlases on their creating
thread. The font owns its backing bytes and borrows the host. `Ttf::open` uses a
fixed raster size; `Ttf::scalable` chooses a size from the physical transform,
up to 384 px, independently of logical layout. Supply your own licensed fonts.

## Rendering contract

Enable `gpu` to submit through `gpu::Submitter` without selecting a driver.
Use `submit` with a `&mut dyn GpuFrame` callback, or `submit_with` and a
`Canvas<G>` implementation for a branded backend frame. `sdl::Submitter` keeps
the concrete SDL callback. Do not reuse a submitter on another device. A 3×3
R8 change counts as 9 atlas bytes and writes 12 bytes to word-aligned scratch;
a 6×3 change counts as 18, not 20. Replaying the same revision uploads nothing.

`UiInstance` is 160 bytes, aligned to 16. Positions and clip rectangles are
logical. The batch scissor is physical. Do not reinterpret integer tags as floats.

| Byte offsets | Fields |
| --- | --- |
| 0 / 16 | Local rect and transformed viewport clip, XYWH |
| 32 / 48 | Affine matrix and translation |
| 56 / 60 | Kind and flags (u32) |
| 64 / 80 | Straight sRGBA including inherited opacity, UV endpoints |
| 96 / 112 | Corner radii clockwise from top left, edge widths starting at top |
| 128 / 144 | Effect parameters and secondary gradient color |

Compile [ui.slang](../extensions/pipit-ui/shaders/ui.slang) and
[patch.slang](../extensions/pipit-ui/shaders/patch.slang) offline. Vertex input
uses the instance buffer and a 16-byte block for width, height, first instance
and image mode. Fragment slots 0 and 1 are the image and R8 atlas. The default
path blends straight alpha in encoded RGBA8 UNORM. Glyph coverage modulates color.
Image flags mark outer edges so nine-slice seams do not apply coverage twice.

Budget at least `160 × instance capacity + atlas pixels + 512` transfer bytes,
plus host canvas work. Only successful submission advances the atlas version.
Rebuild the whole texture on the first frame, after changing emitters or after
skipping an upload. If the device requires recovery, recover it, restore host
resources and clear invalid targets before retrying.
