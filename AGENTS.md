# Pipit engine contributor rules

Use the toolchain pinned in rust-toolchain.toml, a C/C++ compiler and standard Cargo.
Run scripts/setup.sh or scripts/setup.ps1 once. Optional: set PIPIT_CARGO=forge for
local recipes. Do not assume a custom driver, remote builder or a pre-existing cache.
Unset CARGO_TARGET_DIR before verification. Always set SDL_AUDIO_DRIVER=dummy for
examples, tests and probes. Never open the physical audio device or change system volume.

## External feedback

**We are not accepting external pull requests at this stage.** Direct external
contributors to GitHub Issues and [CONTRIBUTING.md](CONTRIBUTING.md). The PR
instructions below apply only to maintainers and release automation.

## Boundaries

- The 12 core crates live under crates/. No extension, facade or application edges,
  including dev, build, renamed, target-specific or dormant dependencies.
- Extensions live under extensions/. Helpers name their family. Every cross-family
  edge needs an exact requires_extensions entry on its owner. Both the package DAG
  and the family DAG must be acyclic. Do not depend on hosts or the umbrella.
- pipit-engine is the only facade. Keep default = [], exports feature-gated,
  SDL forwarding explicit and the default dependency tree free of extensions.
- Generic submitters may depend on pipit-gpu but not either driver under gpu.
  Keep SDL compatibility opt-in. wgpu-native must not enable pipit-sdl/gpu;
  check each consumer in isolation, not just the unified workspace.
- The dependency auditor compiles the same arch_contract.rs as Kani. Change the
  model, proofs, negative tests and resolved closure matrix together. Run
  cargo kani -p pipit-core --harness arch_contract after contract changes.
- Limit Rust files to 600 lines and functions to 140. No new production unwrap
  or expect. Propagate errors or document and encode invariants in types. Remove
  obsolete entries from tools/pipit-xtask/workspace/invariants.txt; never expand
  the budget to accommodate a new panic. Regression cases belong in tests.

## Delivery

Use conventional commits and focused GitHub PRs. Run just check, just audit,
just gate closure and just test (or the matching commands in CI). Report skipped platforms explicitly.
Run just shader-matrix for shader changes and just gpu-parity on Apple Silicon
for graphics changes. Keep generated shader packages under target/, never in Git.
Native SDL checks need SDL3 and optionally SDL3_ttf. Keep all fixtures self-contained.
Use Python 3.11+ and just package on a clean commit to inspect all release archives.
Keep a single committed Cargo.lock. Each public crate inherits workspace.version,
has a local README.md and a byte-identical MITNC-1.0 LICENSE, and declares
license-file, never an SPDX approximation. Keep metadata, the export inventory,
deny.toml and release-plz.toml in sync. Only release automation publishes; do not
upload, push or create tags without explicit authorization.
