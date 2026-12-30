"""Build and run real arm64 macOS clients; audit their direct load commands."""
import os
from pathlib import Path
import platform
import subprocess
import sys



def check(package, example, features, *devices):
    driver = os.environ.get('PIPIT_CARGO', 'cargo')
    cmd = [driver, 'build', '--locked', '-p', package, '--no-default-features',
           '--example', example]
    if features:
        cmd += ['--features', features]
    subprocess.run(cmd, check=True)
    binary = Path(os.getenv('CARGO_TARGET_DIR', 'target')) / 'debug/examples' / example
    subprocess.run([binary], check=True)
    output = subprocess.check_output(['otool', '-arch', 'arm64', '-L', binary], text=True)
    print(f'{package} [{features}]\n{output}', flush=True)
    loads = [line.strip().split(' (compatibility version')[0] for line in output.splitlines()[1:]]
    expected = ['/usr/lib/libSystem.B.dylib', *devices]
    actual = [Path(lib).name if lib.endswith(devices) else lib for lib in loads]
    if sorted(actual) != sorted(expected):
        sys.exit(f'unexpected direct links: {loads}, expected {expected}')


if __name__ == '__main__':
    if (platform.system(), platform.machine()) != ('Darwin', 'arm64'):
        sys.exit('requires arm64 macOS')
    os.environ['SDL_AUDIO_DRIVER'] = 'dummy'
    prefix = Path(os.getenv('SDL3_DIR', '/opt/homebrew/opt/sdl3'))
    if (prefix / 'include/SDL3/SDL_init.h').is_file():
        os.environ.setdefault('SDL3_INCLUDE_DIR', str(prefix / 'include'))
        os.environ.setdefault('SDL3_LIB_DIR', str(prefix / 'lib'))
    check('pipit-headless', 'headless', '')
    check('pipit-engine', 'native_window', 'native', 'libSDL3.0.dylib')
    check('pipit-full', 'client', '')
    check('pipit-full', 'client', 'native', 'libSDL3.0.dylib')
