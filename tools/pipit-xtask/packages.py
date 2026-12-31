"""Package and audit an unpublished workspace with Cargo's local package overlay."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tomllib


ROOT = Path(__file__).resolve().parents[2]
DRIVER = os.environ.get('PIPIT_CARGO', 'cargo')


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read_config(path):
    with open(path, 'rb') as f:
        return tomllib.load(f)


def inspect(package, version, license_bytes, template):
    name = package['name']
    prefix = f'{name}-{version}'
    path = ROOT / 'target' / 'package' / f'{prefix}.crate'
    with tarfile.open(path, 'r:gz') as archive:
        entries = archive.getmembers()
        names = {item.name for item in entries}
        require(len(names) == len(entries), f'{name}: duplicate archive members')
        for item in entries:
            require(item.isfile() and item.name.startswith(prefix + '/') and
                    '..' not in Path(item.name).parts, f'bad entry: {item.name}')

        def read(file):
            return archive.extractfile(f'{prefix}/{file}').read()

        require(read('LICENSE') == license_bytes, f'{name}: license mismatch')
        require(read('README.md').strip(), f'{name}: empty README')
        manifest = tomllib.loads(read('Cargo.toml').decode())['package']
        fields = dict(name=name, version=version, readme='README.md',
                      repository=template['repository'], homepage=template['repository'])
        fields['license-file'] = template['license-file']
        require('license' not in manifest and all(manifest[k] == v for k, v in fields.items()),
                f'{name}: invalid normalized metadata')
        print(f'{name}: {len(entries)} files, {path.stat().st_size} bytes; LICENSE + README verified')


def main():
    os.chdir(ROOT)
    os.environ.pop('CARGO_TARGET_DIR', None)
    os.environ['SDL_AUDIO_DRIVER'] = 'dummy'
    data = json.loads(subprocess.check_output(
        [DRIVER, '--color', 'never', 'metadata', '--locked', '--no-deps', '--format-version=1'],
        env={**os.environ, 'CARGO_TERM_COLOR': 'never'}))
    template = read_config('tools/pipit-xtask/workspace/manifest.toml')
    version = read_config('Cargo.toml')['workspace']['package']['version']
    license_bytes = Path('LICENSE').read_bytes()
    require(hashlib.sha256(license_bytes).hexdigest() == template['license-sha256'],
            'MITNC-1.0 license drift')
    public = {p['name']: p for p in data['packages'] if p['publish'] != []}
    require(len(public) == 24 and set(public) == set(template['packages']) - {'pipit-xtask'},
            'unexpected publish set')
    config = read_config('release-plz.toml')['package']
    group = {p['name'] for p in config if p.get('version_group') == 'pipit'}
    require(group == set(public), 'release group drift')
    leaves = sorted(n for n, p in public.items() if not any(
        dep['name'] in public for dep in p['dependencies']))
    require(leaves, 'no layer zero')
    # A single invocation lets Cargo resolve unpublished siblings in dependency order.
    subprocess.run([DRIVER, 'package', '--locked', '--no-verify', '--workspace',
                    '--exclude', 'pipit-xtask'], check=True)
    for p in public.values():
        inspect(p, version, license_bytes, template)
    for name in leaves:
        subprocess.run([DRIVER, 'package', '--locked', '-p', name], check=True)
        inspect(public[name], version, license_bytes, template)
    print(f'Checked {len(public)} packages; fully verified {len(leaves)}: {", ".join(leaves)}')


if __name__ == '__main__':
    main()
