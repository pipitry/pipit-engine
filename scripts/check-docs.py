"""Check public documentation against workspace metadata; optionally inspect just package output."""
import argparse
from pathlib import Path
import re
import tarfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
REPO = 'https://github.com/pipitry/pipit-engine'
BLOB = f'{REPO}/blob/main/'
POLICY = 'We are not accepting external pull requests at this stage.'
LINK = re.compile(r'\]\(([^)\s]+)\)|^\[[^\]]+\]:\s+(\S+)', re.M)
FEATURE = re.compile(r'^\| `([^`]+)` \|', re.M)


def check_links(path, text, public=False):
    for inline, reference in LINK.findall(text):
        url = inline or reference
        if public and not url.startswith('https://'):
            raise SystemExit(f'{path}: expected an absolute HTTPS URL: {url}')
        target = url.split('#', 1)[0]
        if target.startswith(BLOB):
            local = ROOT / target.removeprefix(BLOB)
        elif not target or '://' in target:
            continue
        else:
            local = path.parent / target
        if not local.is_file():
            raise SystemExit(f'{path}: missing link target: {url}')


def check_features(path, text, features):
    rows = FEATURE.findall(text)
    if sorted(rows) != sorted(features) or (not rows and '| None |' not in text):
        raise SystemExit(f'{path}: feature rows {rows}, expected {sorted(features)}')


def check_archive(name, version, readme):
    prefix = f'{name}-{version}'
    with tarfile.open(ROOT / 'target/package' / f'{prefix}.crate', 'r:gz') as archive:
        for source in (readme, ROOT / 'LICENSE'):
            with archive.extractfile(f'{prefix}/{source.name}') as entry:
                if entry.read() != source.read_bytes():
                    raise SystemExit(f'{prefix}: {source.name} differs from the checkout')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--archives', action='store_true', help='compare README and LICENSE bytes')
    args = parser.parse_args()
    workspace = tomllib.loads((ROOT / 'Cargo.toml').read_text())['workspace']
    packages = {}
    for directory in workspace['members']:
        manifest = tomllib.loads((ROOT / directory / 'Cargo.toml').read_text())
        pkg = manifest['package']
        if pkg.get('publish') is not False:
            packages[pkg['name']] = (ROOT / directory / pkg['readme'], manifest.get('features', {}))
    if len(packages) != 24:
        raise SystemExit(f'Expected 24 public crates, found {len(packages)}')

    for file in ('README.md', 'README.zh-CN.md', 'CONTRIBUTING.md', 'AGENTS.md'):
        path = ROOT / file
        text = path.read_text(encoding='utf-8')
        if ('当前阶段暂不接受外部 PR' if file == 'README.zh-CN.md' else POLICY) not in text:
            raise SystemExit(f'{file}: missing external PR policy')
        if file.startswith('README'):
            check_features(path, text, packages['pipit-engine'][1])
            for name in packages:
                if f'https://crates.io/crates/{name})' not in text:
                    raise SystemExit(f'{file}: missing {name}')
        check_links(path, text)
    print('External PR policy: 4/4; bilingual crate inventory and facade features: OK')
    for path in (ROOT / 'docs').glob('*.md'):
        check_links(path, path.read_text(encoding='utf-8'))

    print('| Crate | Lines | English + navigation | Relative links | Banned terms | Features | Archive |')
    print('| --- | ---: | --- | ---: | ---: | ---: | --- |')
    for name, (path, features) in sorted(packages.items()):
        text = path.read_text(encoding='utf-8')
        nav = (f'Part of [Pipit Engine]({REPO}) · [简体中文总览]({BLOB}README.zh-CN.md)'
               f' · [docs.rs](https://docs.rs/{name})')
        if not text.startswith(f'# {name}\n\n{nav}\n'):
            raise SystemExit(f'{name}: missing title or navigation')
        body = text.removeprefix(f'# {name}\n\n{nav}\n')
        if re.search(r'[\u3400-\u9fff]', body) or not re.search(r'[A-Za-z]{4,}', body):
            raise SystemExit(f'{name}: expected English prose')
        if match := re.search(r'forge|pvz|spine|cnb|/Users/|/home/', text, re.I):
            raise SystemExit(f'{name}: unexpected term {match[0]}')
        if f'[MITNC-1.0]({BLOB}LICENSE)' not in text:
            raise SystemExit(f'{name}: missing license link')
        check_links(path, text, public=True)
        check_features(path, text, features)
        if args.archives:
            check_archive(name, workspace['package']['version'], path)
        print(f'| {name} | {len(text.splitlines())} | OK | 0 | 0 | {len(features)} | '
              f'{"OK" if args.archives else "not checked"} |')
    print(f'Checked {len(packages)} public crates and all local documentation links.')


if __name__ == '__main__':
    main()
