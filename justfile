export PIPIT_CARGO := env('PIPIT_CARGO', 'cargo')
export SDL_AUDIO_DRIVER := 'dummy'
unexport CARGO_TARGET_DIR

default:
    @just --list

check:
    {{PIPIT_CARGO}} fmt --all -- --check
    {{PIPIT_CARGO}} check --locked --workspace --all-targets
    {{PIPIT_CARGO}} clippy --locked --workspace --all-targets

gate task:
    {{PIPIT_CARGO}} run --locked -p pipit-xtask -- {{task}}

audit: (gate "arch") (gate "debt") (gate "publish-check")
    cargo deny --locked --workspace --all-features check licenses

test:
    {{PIPIT_CARGO}} test --locked --workspace
    ./scripts/matrix.sh

gpu-parity:
    python3 scripts/gpu-parity.py

shader-matrix spine='':
    python3 scripts/shader-matrix.py {{if spine == '' { '' } else { '--spine ' + quote(spine) }}}

package:
    python3 tools/pipit-xtask/packages.py

kani:
    cargo kani -p pipit-core --harness arch_contract
