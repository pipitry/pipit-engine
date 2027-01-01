"""Run the same downstream test binary against three real Metal configurations."""
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / 'target/gpu-conformance'
MANIFEST = '''[workspace]
[package]
name = "gpu-conformance"
version = "0.0.0"
edition = "2024"
publish = false
[[bin]]
name = "gpu-conformance"
path = "../../scripts/gpu-parity/main.rs"
[dependencies]
pipit-gpu = { path = "../../crates/pipit-gpu" }
pipit-sdl = { path = "../../crates/pipit-sdl", features = ["gpu"] }
pipit-wgpu = { path = "../../crates/pipit-wgpu" }
pipit-2d = { path = "../../crates/pipit-2d", features = ["gpu"] }
pipit-ui = { path = "../../extensions/pipit-ui", features = ["gpu"] }
pipit-particles = { path = "../../extensions/pipit-particles", features = ["gpu"] }
image = { version = "0.25", default-features = false, features = ["png"] }
bytemuck = "1"
'''


def main():
    if (sys.platform, platform.machine()) != ('darwin', 'arm64'):
        raise SystemExit('Apple Silicon Metal required')
    os.environ.pop('CARGO_TARGET_DIR', None)
    os.environ['SDL_AUDIO_DRIVER'] = 'dummy'
    cargo = os.environ.get('PIPIT_CARGO', 'cargo')
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / 'report.txt').unlink(missing_ok=True)
    subprocess.run([sys.executable, 'scripts/shader-matrix.py', '--fixtures', '--output', OUT],
                   check=True, cwd=ROOT)
    (OUT / 'Cargo.toml').write_text(MANIFEST, encoding='utf-8')
    shutil.copyfile(ROOT / 'Cargo.lock', OUT / 'Cargo.lock')
    # Resolve only from the workspace lock and the sources fetched by setup.
    subprocess.run([cargo, 'build', '--offline'], cwd=OUT, check=True)
    probe = OUT / 'target/debug/gpu-conformance'
    with (OUT / 'report.txt').open('w', encoding='utf-8') as log:
        with subprocess.Popen([probe], cwd=OUT, stdout=subprocess.PIPE, text=True) as child:
            for line in child.stdout:
                print(line, end='', flush=True)
                log.write(line)
            if child.wait():
                raise SystemExit(f'parity failed (exit {child.returncode})')
    print('Report:', OUT / 'report.txt')


if __name__ == '__main__':
    main()
