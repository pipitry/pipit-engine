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
