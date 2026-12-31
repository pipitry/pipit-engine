"""Compile two real crate snapshots against the same locked dependencies, then pair."""
import csv
import json
import os
from pathlib import Path
import subprocess
import statistics

ROOT = Path(__file__).resolve().parents[1]
BASE = '08848caf947793e16bfab2c5bcae4809855984ba'
OUT = ROOT / 'target/mod-opt'


def build():
    # No dev edges (in particular no reverse edge or feature on pipit-mod).
    messages = subprocess.check_output([
        'cargo', 'build', '--locked', '--release', '--message-format=json',
        '-p', 'pipit-quickjs', '-p', 'pipit-mod', '--features', 'pipit-quickjs/serde',
    ], text=True)
    libs = {}
    for line in messages.splitlines():
        entry = json.loads(line)
        for file in entry.get('filenames', []):
            if file.endswith('.rlib'):
                libs[entry['target']['name']] = file
    rustc = ['rustc', '--edition=2024', '-Copt-level=3', '-Dwarnings',
             '-Ldependency=target/release/deps', f'-Ldependency={OUT}']
    # Compile both via rustc with identical flags and unique crate disambiguators.
    for side in ('old', 'new'):
        for name, deps in [('quickjs', 'quickjs_oxide blake3 serde serde_json'),
                           ('mod', 'serde serde_json toml sha2 semver')]:
            folder = Path('extensions') / f'pipit-{name}' / 'src'
            source = ROOT / folder
            if side == 'old':
                source = OUT / 'base' / folder
                paths = subprocess.check_output(['git', 'ls-tree', '-r', '--name-only', BASE,
                                                 '--', folder], text=True)
                for path in paths.splitlines():
                    dest = OUT / 'base' / path
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    dest.write_bytes(subprocess.check_output(['git', 'show', f'{BASE}:{path}']))
            crate = f'{side}_{name}'
            dest = OUT / f'lib{crate}.rlib'
            args = ['--crate-type=rlib', '--crate-name', crate, str(source / 'lib.rs'), '-o', dest]
            if name == 'quickjs':
                for flag in ['runtime', 'serde', 'checksum']:
                    args.extend(['--cfg', f'feature="{flag}"'])
            else:
                args.extend(['--extern', f'pipit_quickjs={libs[side + "_quickjs"]}'])
            for dep in deps.split():
                args.extend(['--extern', f'{dep}={libs[dep]}'])
            subprocess.run(rustc + args, check=True)
            libs[crate] = dest
    args = ['scripts/mod-perf.rs', '-o', OUT / 'paired']
    for dep in ['old_mod', 'old_quickjs', 'new_mod', 'new_quickjs', 'serde_json']:
        args.extend(['--extern', f'{dep}={libs[dep]}'])
    subprocess.run(rustc + args, check=True)


def run(round_id):
    order = 'AB' if round_id % 2 else 'BA'
    path = OUT / f'round-{round_id}.csv'
    with path.open('w') as output:
        subprocess.run([OUT / 'paired', order], stdout=output, check=True)
    results = {}
    with path.open() as f:
        for name, a, b in csv.reader(f):
            old, new = results.setdefault(name, ([], []))
            for dest, sample in [(old, a), (new, b)]:
                dest.append(int(sample) / 1000)
    return results


def quantiles(samples):
    ordered = sorted(samples)
    return [ordered[(len(samples) * p + 99) // 100 - 1] for p in (50, 95, 99)]


def provenance():
    def read(*args):
        return subprocess.check_output(args, text=True).strip()

    target = next(line.removeprefix('host: ') for line in read('rustc', '-vV').splitlines()
                  if line.startswith('host: '))
    return [f"HEAD: {read('git', 'rev-parse', 'HEAD')}", f'Base: {BASE}',
            'Worktree: ' + ('dirty' if read('git', 'status', '--porcelain') else 'clean'),
            f"Toolchain: {read('rustc', '-V')}", f'Target: {target}']


def summary(runs, metadata):
    lines = ['# Mod paired release benchmark', '', *metadata, '',
             'Single thread, five processes, 12 warmup pairs per case. Alternate AB/BA within each run and reverse starting order each run.',
             'Nearest rank in µs per step or operation. CSV rows: case, old ns, new ns. One operation per timing, including service validation.',
             'Median rows are medians of five process quantiles and ratios, not pooled. Ratios are old/new; >1 is faster. A zero denominator makes the ratio and its five-run median N/A.',
             'event-read-4608 isolates the production guarded read vs captured stringify within the optimized keyed bridge.', '',
             '| Case | Run | N | Old P50/P95/P99 (µs) | New P50/P95/P99 (µs) | Speedup P50/P95/P99 |',
             '|---|---:|---:|---:|---:|---:|']
    for case in runs[0]:
        stats = []
        for index, data in enumerate(runs, 1):
            old, new = map(quantiles, data[case])
            ratios = [a / b if b else None for a, b in zip(old, new)]
            row = old + new + ratios
            stats.append(row)
            lines.append(format_row(case, index, len(data[case][0]), row))
        medians = [None if None in column else statistics.median(column) for column in zip(*stats)]
        lines.append(format_row(case, 'median', '-', medians))
    return '\n'.join(lines) + '\n'


def format_row(case, index, count, values):
    def triple(start, decimals):
        return ' / '.join('N/A' if v is None else f'{v:.{decimals}f}'
                          for v in values[start:start+3])
    return f'| {case} | {index} | {count} | {triple(0, 3)} | {triple(3, 3)} | {triple(6, 2)} |'


if __name__ == '__main__':
    os.chdir(ROOT)
    os.environ.pop('CARGO_TARGET_DIR', None)
    os.environ['SDL_AUDIO_DRIVER'] = 'dummy'
    OUT.mkdir(parents=True, exist_ok=True)
    metadata = provenance()
    build()
    results = []
    for i in range(1, 6):
        results.append(run(i))
        print(f'Completed process {i}/5', flush=True)
    report = summary(results, metadata)
    (OUT / 'bench-summary.md').write_text(report)
    print(report)
