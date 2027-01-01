# Offline shaders and the PIPSHD01 / PIPSHD02 contract

One package describes one logical entry in one stage. Compile trusted Slang
sources ahead of time with [pipit-shaderc](../tools/pipit-shaderc/README.md).
Keep the tool versions with your build configuration. The renderer needs
neither Slang nor a shader translation tool on the end user's machine.

```sh
cargo build --locked -p pipit-shaderc
mkdir -p target/shaders
src=tools/pipit-shaderc/fixtures
compiler=target/debug/pipit-shaderc
"$compiler" compile vertex position "$src/triangle.slang" target/shaders/triangle.pshd --msl
"$compiler" compile fragment shade "$src/tint.slang" target/shaders/tint.pshd --msl
"$compiler" check target/shaders/tint.pshd
```

`slangc` produces SPIR-V 1.3, `spirv-val` checks Vulkan 1.1 and `spirv-cross`
reflects the entry, group dimensions and resources. `--msl` emits Metal source;
`--validate-metal` additionally invokes the macOS Metal compiler. `--dxil`
requires `dxc` and `dxv`. An unavailable requested target fails the build rather
than silently disappearing. `check` regenerates targets from the embedded SPIR-V
and compares the entire package, so compiler versions matter.

Run `just shader-matrix` for the 32 Engine entries, or pass a read-only
checkout as `just shader-matrix /path/to/pipit-spine` for all 38. The matrix
builds with `--msl --wgsl`, runs `check` per entry, and removes temporary packages.
The separate wgpu test fixtures are not part of the 32. To include those 13
entries run `python3 scripts/shader-matrix.py --fixtures`. Ubuntu 24.04 CI uses
Slang 2026.24.2, `spirv-tools` and `spirv-cross` from apt; both passes must use
the same tools. This checks generated MSL bytes, not Metal execution.

On wgpu, `ShaderPolicy::Auto` prefers a common WGSL pair, but accepts a
SPIR-V-only program in the same session. An invalid selected WGSL module
fails rather than falling back. `ForceWgsl` and `ForceSpirV` isolate the two
runtime paths in [Metal parity](rendering.md#metal-parity).

## Bind against the host, not the file

Declare the layout independently. Map device format flags to a preference list,
not a cast. For the fragment shader above:

```rust
use pipit_pshd::{Binding, Format, Kind, Layout, Payload, Shader, Stage};

fn tint<'a>(bytes: &'a [u8], supported: &[Format]) -> Result<Payload<'a>, &'static str> {
    let expected = Layout::new(Stage::Fragment, [0; 3], vec![
        Binding { kind: Kind::Sampler, slot: 0, bytes: 0 },
        Binding { kind: Kind::Uniform, slot: 0, bytes: 16 },
    ])?;
    Shader::from_bytes(bytes)?.select("shade", &expected, supported)
}
```

Use `Payload.entry`, not necessarily the logical name. SPIR-V retains the source
entry; WGSL, Metal and DXIL export `pipit_main`. Keep code and the NUL-terminated entry
alive through creation. MSL already ends with NUL. Copy to aligned word storage
if required by the receiving API. A graphics program needs a common format for
both stages. Input semantics, stage linkage, attachment formats and hardware
limits remain the host's responsibility.

| Stage | Read set / space | Write set / space | Uniform set / space |
| --- | --- | --- | --- |
| Vertex | 0 | — | 1 |
| Fragment | 2 | — | 3 |
| Compute | 0 | 1 | 2 |

Set numbers are for SPIR-V; spaces are for DXIL. Pack reads in sampler-pair,
texture, buffer order and writes in texture, buffer order. DXIL uses t/s, u and
b registers. Metal numbers textures separately (sampled, read, write) and
buffers separately (uniform, read, write). Use `Layout::locations()` rather than
reusing Vulkan binding numbers. Explicitly annotate Slang resources with
`[[vk::binding(binding, set)]]`. Avoid implicit slots, arrays of descriptors,
push constants and padded storage structs.

With `--wgsl`, only the private portable copy splits each sampled pair into
its texture at the existing binding and a sampler at binding 32 + slot in the
same group. Other locations stay fixed. The stored SPIR-V is always original.
Only storage images proved not to be read are narrowed to write-only.

## Wire format

The limit is 64 MiB. All integers are little-endian u32; offsets start at byte
zero. A reader checks structure and payload headers, not code provenance or
execution safety.

| Region | Contents in order |
| --- | --- |
| 36-byte header | ASCII `PIPSHD01` or `PIPSHD02`, stage (1 vertex, 2 fragment, 3 compute), XYZ workgroup, entry byte count, binding count, payload count |
| Entry | ASCII identifier, 1–255 bytes, no NUL, zero-padded to four bytes |
| Bindings | Kind, slot, size; sort by kind then contiguous zero-based slot |
| Directory | Format, offset, length; strictly increasing (1 SPIR-V, 2 MSL, 3 DXIL; 4 WGSL required in 02, forbidden in 01) |
| Payloads | Directory order, zero-padded to four bytes; length excludes padding. No gaps or overlaps. |
| Trailer | FNV-1a 32 over all preceding bytes, for accidental corruption only |

WGSL is nonempty UTF-8 without NUL, including at the end. Packages without
WGSL retain the original 01 encoding. SDL never advertises WGSL.

Kinds 1–6 are sampler pair, read texture, read buffer, write texture, write
buffer and uniform. Limits are 16 sampler pairs, four uniforms and eight of
each other kind. Texture sizes are zero; uniform sizes are positive multiples
of 16 and storage strides are positive multiples of four. Graphics stages have
zero workgroup dimensions and no writes. Compute dimensions are positive with
product at most 1024. [Device paths](rendering.md#compute-paths) impose tighter limits.
