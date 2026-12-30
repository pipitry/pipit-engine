#!/usr/bin/env bash
# Requires rustup and a host C/C++ toolchain. No services or Git hooks installed.
set -euo pipefail
cd "$(dirname "$0")/.."
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo_driver="${PIPIT_CARGO:-cargo}"
rustup show active-toolchain
"$cargo_driver" fetch --locked
"$cargo_driver" check --locked --workspace --all-targets
