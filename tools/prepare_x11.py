"""Build the separate Windows Cygwin/X runtime and matching source bundle. No install."""
import concurrent.futures
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import zipfile

HERE = Path(__file__).resolve().parent
LOCK = HERE / 'x11-packages.json'
OUT = HERE.parent / 'target/release'
OUT.mkdir(exist_ok=True, parents=True)
CACHE = OUT.parent / 'x11-cache'
CACHE.mkdir(exist_ok=True)
PACKAGES = json.loads(LOCK.read_bytes())


def fetch(item):
    path, size, digest = item
    file = CACHE / Path(path).name
    def verified():
        return (file.exists() and file.stat().st_size == int(size)
                and hashlib.sha512(file.read_bytes()).hexdigest() == digest)
    if not verified():
        for mirror in ('mirrors.kernel.org/sourceware/cygwin', 'mirrors.dotsrc.org/cygwin',
                       'cygwin.mirror.constant.com'):
            subprocess.run(['curl.exe', '-fsSL', '--max-time', '150',
                            'https://' + mirror + '/' + path, '-o', str(file)])
            if verified():
                break
        else:
            raise ValueError(path)
    return file


def sources():
    entries = {p['source'][0]: p['source'] for p in PACKAGES.values()}
    with concurrent.futures.ThreadPoolExecutor(5) as pool, zipfile.ZipFile(
            OUT / 'X11-sources.zip', 'w') as archive:
        archive.write(LOCK, LOCK.name)
        archive.write(__file__, Path(__file__).name)
        for file in pool.map(fetch, entries.values()):
            archive.write(file, file.name)


def runtime():
    files = {}
    with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
        base = Path(tmp)
        with concurrent.futures.ThreadPoolExecutor(5) as pool:
            for file in pool.map(fetch, (p['install'] for p in PACKAGES.values())):
                subprocess.run(['tar.exe', '-xf', str(file), '-C', tmp], check=True)
        for file in (base / 'usr/bin').iterdir():
            if file.name in ('XWin.exe', 'sh.exe', 'xkbcomp.exe', 'nc.exe') or (
                    file.suffix == '.dll' and file.name not in
                    ('cygformw-10.dll','cyghistory7.dll','cygmenuw-10.dll',
                     'cygpanelw-10.dll','cygticw-10.dll')):
                files['bin/' + file.name] = file
        for file in (base / 'usr/share/xkeyboard-config-2').rglob('*'):
            if not file.is_symlink() and file.is_file():
                files['usr/share/X11/xkb/' + file.relative_to(
                    base / 'usr/share/xkeyboard-config-2').as_posix()] = file
        for file in (base / 'usr/share/doc').rglob('*'):
            if not file.is_symlink() and file.is_file() and any(
                    part in file.name.lower() for part in ('copying', 'license','copyright','authors')):
                files[file.relative_to(base).as_posix()] = file
        files[LOCK.name] = LOCK
        target = OUT / 'X11.tar'
        with tarfile.open(target, 'w', format=tarfile.GNU_FORMAT) as tar:
            for dest, file in sorted(files.items()):
                entry = tarfile.TarInfo(dest)
                entry.size = file.stat().st_size
                entry.mode = 0o755 if dest.startswith('bin/') else 0o644
                with file.open('rb') as stream:
                    tar.addfile(entry, stream)
        print(len(files), target, target.stat().st_size, hashlib.sha256(target.read_bytes()).hexdigest())


if __name__ == '__main__':
    if '--sources' in sys.argv:
        sources()
    else:
        runtime()
