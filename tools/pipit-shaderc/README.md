# pipit-shaderc

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-shaderc)

`pipit-shaderc` compiles a single Slang entry point into a portable `.pshd` shader package offline.

- Validate SPIR-V and reflect the actual resource bindings and workgroup size.
- Add WGSL, Metal source or validated DXIL to the same package.
- Rebuild a package from its SPIR-V and compare the result byte for byte.

## Install the CLI

```sh
cargo install pipit-shaderc --version '^0.1' --locked
```

This is a binary, not a library dependency. To load its output, add the reader to your game's `Cargo.toml`:

```toml
[dependencies]
pipit-pshd = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| None | No Cargo features are declared. Select targets with command-line options. |

## Compile and verify a triangle

With `slangc`, `spirv-val` and `spirv-cross` on `PATH`, run from the Pipit repository root:

```sh
pipit-shaderc compile vertex position tools/pipit-shaderc/fixtures/triangle.slang triangle.pshd --msl
pipit-shaderc check triangle.pshd
```

`compile` takes a stage (`vertex`, `fragment` or `compute`), entry name, source path and output path. The output directory must exist. SPIR-V is always included.

- `--msl` adds source, not a compiled Metal library. Add `--validate-metal` to `compile` or `check` to exercise the macOS Metal compiler.
- `--wgsl` adds a `PIPSHD02` payload. The compiler splits sampled pairs in a private copy, validates it for Vulkan 1.1, then uses Naga to emit, reparse and verify the WGSL interface. `check` detects the payload automatically. Without this flag the writer still produces `PIPSHD01`.
- `--dxil` requires `dxc` and `dxv`. Keep the same tool versions when running `check`.

In the source checkout, `just shader-matrix` compiles and checks every Engine entry with both `--msl` and `--wgsl`.

Only process trusted inputs. See [shader formats and binding rules](https://github.com/pipitry/pipit-engine/blob/main/docs/shaders.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
