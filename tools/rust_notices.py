"""Collect license texts for Rust dependencies used by the Windows build."""

import json
from pathlib import Path
import subprocess
import sys


def main(destination):
    metadata = json.loads(subprocess.check_output([
        'cargo', 'metadata', '--format-version', '1', '--locked', '--offline',
        '--filter-platform', 'x86_64-pc-windows-msvc',
    ], cwd=Path(__file__).resolve().parents[1]))
    texts = {}
    packages = []
    for package in metadata['packages']:
        if not package['source']:
            continue
        name = f"{package['name']} {package['version']}"
        packages.append(f"{name}    {package['license']}")
        root = Path(package['manifest_path']).parent
        for path in sorted(root.iterdir()):
            if path.name.upper().startswith(('LICENSE', 'COPYING', 'NOTICE', 'LICENCE')) and path.is_file():
                text = path.read_text(encoding='utf-8-sig').strip()
                texts.setdefault(text, []).append(name)

    with destination.open('w', encoding='utf-8', newline='\n') as out:
        print('VeyShell | Rust dependencies for Windows x64\n', file=out)
        print(*sorted(packages), sep='\n', file=out)
        for text, crates in texts.items():
            print('\n' + '=' * 72, *sorted(crates), '', text, sep='\n', file=out)


if __name__ == '__main__':
    main(Path(sys.argv[1]))
