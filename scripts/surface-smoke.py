"""Main-thread SDL + wgpu probe without introducing a cross-backend Cargo edge."""
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
os.environ.pop('CARGO_TARGET_DIR', None)
os.environ['SDL_AUDIO_DRIVER'] = 'dummy'
output = ROOT / 'target' / 'surface-smoke'
output.mkdir(parents=True, exist_ok=True)
messages = subprocess.check_output([
    'cargo', 'build', '--locked', '--no-default-features', '--message-format=json',
    '-p', 'pipit-sdl', '-p', 'pipit-wgpu', '--features', 'pipit-sdl/window',
], text=True)
libs = {}
paths = set()
for line in messages.splitlines():
    entry = json.loads(line)
    paths.update(entry.get('linked_paths', []))
    for file in entry.get('filenames', []):
        if file.endswith('.rlib'):
            name = entry['target']['name']
            if name == 'pipit_sdl':
                if entry['features'] != ['window']:
                    raise RuntimeError(f"unexpected SDL features: {entry['features']}")
                print('pipit-sdl: window only', flush=True)
            libs[name] = file
binary = output / ('surface.exe' if os.name == 'nt' else 'surface')
args = ['rustc', '--edition=2024', '-Dwarnings', '-Ldependency=target/debug/deps',
        'scripts/surface-smoke.rs', '-o', binary]
for name in ['pipit_sdl', 'pipit_wgpu']:
    args.extend(['--extern', f'{name}={libs[name]}'])
for path in sorted(paths):
    args.extend(['-L', path])
subprocess.run(args, check=True)
subprocess.run([binary], check=True, timeout=90)
