#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
run() {
    printf '\n== %s [%s] ==\n' "$1" "${2:-none}"
    local driver="${PIPIT_CARGO:-cargo}"
    if [[ $# == 1 ]]; then
        "$driver" test --locked -p "$1" --no-default-features
    else
        "$driver" test --locked -p "$1" --no-default-features --features "$2"
    fi
}
run pipit-engine
run pipit-engine full-core
for crate in pipit-2d pipit-ui pipit-particles pipit-full; do
    run "$crate" gpu
done
for feature in gpu gpu,ui,particles wgpu wgpu,ui,particles full-core,wgpu; do
    run pipit-engine "$feature"
done
# Linkable SDL SDK required. CI checks the bridges separately against headers.
if [[ "${PIPIT_NATIVE_MATRIX:-0}" == 1 ]]; then
    "${PIPIT_CARGO:-cargo}" test --locked -p pipit-sdl --features gpu,window --test gpu_traits
    "${PIPIT_CARGO:-cargo}" test --locked -p pipit-sdl --features gpu,window --doc
    "${PIPIT_CARGO:-cargo}" test --locked -p pipit-particles --features sdl --test sdl_compat
    run pipit-ui gpu,ttf
    for feature in wgpu-native wgpu-native,window,audio,ui,particles native native,wgpu native,wgpu,ui,particles; do
        run pipit-engine "$feature"
    done
    "${PIPIT_CARGO:-cargo}" test --locked -p pipit-engine --all-features
fi
run pipit-engine full-extensions
run pipit-engine full-core,full-extensions
for feature in checksum runtime build serde; do
    run pipit-quickjs "$feature"
done
run pipit-mod
run pipit-ui hot-reload
for feature in pack native-runtime build; do
    run pipit-addressables "$feature"
done
