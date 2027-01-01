"""Run the offline CLI in temporary storage; optionally retain parity fixtures."""
import argparse
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ENTRY = re.compile(r'\[shader\("(vertex|fragment|compute)"\)\]\s*'
                   r'(?:\[numthreads\([^]]+\)\]\s*)?\w+\s+(\w+)\s*\(')


def inventory(repo, files, count, fixtures=False):
    paths = subprocess.check_output(['git', '-C', repo, 'ls-files', '-z', '*.slang'])
    sources = [Path(os.fsdecode(p)) for p in paths.split(b'\0') if p]
    sources = [p for p in sources if p.is_relative_to('crates/pipit-wgpu/tests/fixtures') == fixtures]
    entries = []
    for path in sources:
        source = (repo / path).read_text(encoding='utf-8')
        points = ENTRY.findall(source)
        if len(points) != source.count('[shader('):
            raise SystemExit(f'{path}: unrecognized entry point')
        entries.extend((path, stage, name) for stage, name in points)
    if len(sources) != files or len(entries) != count or len(set(entries)) != count:
        raise SystemExit(f'{repo}: expected {files} sources/{count} entries, '
                         f'got {len(sources)}/{len(entries)}; review the inventory')
    return entries


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--spine', type=Path, help='also check this read-only Spine checkout')
    parser.add_argument('--fixtures', action='store_true', help='check the 13 additional wgpu test shaders')
    parser.add_argument('--output', type=Path, help='keep verified packages for the parity host')
    args = parser.parse_args()
    os.environ.pop('CARGO_TARGET_DIR', None)
    os.environ['SDL_AUDIO_DRIVER'] = 'dummy'
    cargo = os.environ.get('PIPIT_CARGO', 'cargo')
    subprocess.run([cargo, 'build', '--locked', '-p', 'pipit-shaderc'], cwd=ROOT, check=True)
    compiler = ROOT / 'target' / 'debug' / 'pipit-shaderc'
    repos = [('Engine', ROOT, 23, 32)]
    if args.fixtures:
        repos.append(('Fixtures', ROOT, 13, 13))
    if args.spine:
        repos.append(('Spine', args.spine.resolve(), 3, 6))
    done = 0
    with tempfile.TemporaryDirectory(prefix='pipit-shaders-') as directory:
        if args.output:
            args.output.mkdir(parents=True, exist_ok=True)
        for label, repo, files, count in repos:
            for source, stage, name in inventory(repo, files, count, label == 'Fixtures'):
                output = Path(directory) / 'shader.pshd'
                subprocess.run([compiler, 'compile', stage, name, repo / source, output,
                                '--msl', '--wgsl'], check=True, stdout=subprocess.DEVNULL)
                checked = subprocess.check_output([compiler, 'check', output], text=True)
                if (output.read_bytes()[:8] != b'PIPSHD02' or 'Wgsl pipit_main ' not in checked
                        or 'Msl pipit_main ' not in checked or f'SpirV {name} ' not in checked):
                    raise SystemExit(f'{source}:{name}: missing expected payload or entry')
                done += 1
                print(f'PASS {label} {source} {stage} {name}', flush=True)
                if args.output:
                    key = f'{label}-{source.stem}-{name}.pshd'
                    (args.output / key).write_bytes(output.read_bytes())
                    if name in {'streamVertex', 'constant', 'ballistic_vertex', 'ballistic_fragment'}:
                        legacy = args.output / ('Legacy-' + key)
                        legacy.unlink(missing_ok=True)
                        subprocess.run([compiler, 'compile', stage, name, repo / source, legacy],
                                       check=True, stdout=subprocess.DEVNULL)
                        if legacy.read_bytes()[:8] != b'PIPSHD01':
                            raise SystemExit(f'{source}: expected legacy SPIR-V')
                output.unlink()
    print(f'{done}/{sum(repo[3] for repo in repos)} compile + byte-identical check')


if __name__ == '__main__':
    main()
