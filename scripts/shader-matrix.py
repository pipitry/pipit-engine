"""Exercise the actual offline CLI; all products live in a temporary directory."""
import argparse
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ENTRY = re.compile(r'\[shader\("(vertex|fragment|compute)"\)\]\s*'
                   r'(?:\[numthreads\([^]]+\)\]\s*)?\w+\s+(\w+)\s*\(')


def inventory(repo, files, count):
    paths = subprocess.check_output(['git', '-C', repo, 'ls-files', '-z', '*.slang'])
    sources = [Path(os.fsdecode(p)) for p in paths.split(b'\0') if p]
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
    args = parser.parse_args()
    os.environ.pop('CARGO_TARGET_DIR', None)
    os.environ['SDL_AUDIO_DRIVER'] = 'dummy'
    subprocess.run(['cargo', 'build', '--locked', '-p', 'pipit-shaderc'], cwd=ROOT, check=True)
    compiler = ROOT / 'target' / 'debug' / 'pipit-shaderc'
    repos = [('Engine', ROOT, 23, 32)]
    if args.spine:
        repos.append(('Spine', args.spine.resolve(), 3, 6))
    done = 0
    with tempfile.TemporaryDirectory(prefix='pipit-shaders-') as directory:
        output = Path(directory) / 'shader.pshd'
        for label, repo, files, count in repos:
            for source, stage, name in inventory(repo, files, count):
                subprocess.run([compiler, 'compile', stage, name, repo / source, output,
                                '--msl', '--wgsl'], check=True, stdout=subprocess.DEVNULL)
                checked = subprocess.check_output([compiler, 'check', output], text=True)
                if (output.read_bytes()[:8] != b'PIPSHD02' or 'Wgsl pipit_main ' not in checked
                        or 'Msl pipit_main ' not in checked or f'SpirV {name} ' not in checked):
                    raise SystemExit(f'{source}:{name}: missing expected payload or entry')
                done += 1
                print(f'PASS {label} {source} {stage} {name}', flush=True)
                output.unlink()
    print(f'{done}/{sum(repo[3] for repo in repos)} compile + byte-identical check')


if __name__ == '__main__':
    main()
