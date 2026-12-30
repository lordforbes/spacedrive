#!/usr/bin/env python3
"""Collect dependency license texts from Cargo's resolved source trees.

The inventory is deliberately conservative: the native workspace and the core
workspace resolve more packages than this Mac build links. No local source paths
or credentials are written into the output.
"""
import argparse
import hashlib
import json
import re
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--metadata', type=Path, action='append', required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    packages = {}
    for path in args.metadata:
        for package in json.loads(path.read_text())['packages']:
            packages[package['id']] = package
    records = []
    missing = []
    for package in sorted(packages.values(), key=lambda p: (p['name'], p['version'], p['id'])):
        base = Path(package['manifest_path']).parent
        candidates = set()
        if package.get('license_file'):
            candidates.add(base / package['license_file'])
        patterns = ('LICENSE*', 'LICENCE*', 'COPYING*', 'NOTICE*')
        for pattern in patterns:
            candidates.update(base.glob(pattern))
        if not any(p.is_file() for p in candidates):
            # Workspace crates often keep the license at their repository root.
            for parent in list(base.parents)[:5]:
                found = {p for pattern in patterns for p in parent.glob(pattern) if p.is_file()}
                if found:
                    license_id = package.get('license') or ''
                    named = {p for p in found if (
                        ('Apache' in license_id and 'APACHE' in p.name.upper()) or
                        ('MIT' in license_id and 'MIT' in p.name.upper()) or
                        ('GPL' in license_id and 'GPL' in p.name.upper())
                    )}
                    candidates.update(named or found)
                    break
        # Some registry archives omit their upstream license files. Keep any
        # verified, version-specific supplements in source for offline packaging.
        supplement = Path(__file__).resolve().parents[2] / 'docs/fork/dependency-licenses' / f"{package['name']}-{package['version']}"
        if supplement.is_dir():
            candidates.update(p for p in supplement.iterdir() if p.is_file())
        candidates = sorted(p for p in candidates if p.is_file())
        key = re.sub(r'[^a-zA-Z0-9_.-]', '_', package['name'] + '-' + package['version'])
        key += '-' + hashlib.sha256(package['id'].encode()).hexdigest()[:10]
        record = dict(name=package['name'], version=package['version'],
                      license=package.get('license'), source=package.get('source'),
                      repository=package.get('repository'), files=[])
        for index, path in enumerate(candidates):
            name = f'{key}-{index}-{path.name}'
            (args.out / name).write_bytes(path.read_bytes())
            record['files'].append(name)
        if not candidates:
            missing.append(f"{package['name']} {package['version']}")
        records.append(record)
    (args.out / 'inventory.json').write_text(json.dumps(records, indent=2) + '\n')
    (args.out / 'README.txt').write_text(
        'Spacedrive DA Preview dependency source-license inventory\n\n'
        'This includes resolved workspace packages, including packages not linked\n'
        'into the Mac preview. See inventory.json for package versions, license\n'
        'identifiers, upstream repositories and the collected license files.\n'
        'The native UI links GPL-3.0-or-later zlog, ztracing and ztracing_macro.\n'
        'Their source revisions are pinned by apps/native/Cargo.lock.\n'
        'Fork source: https://github.com/lordforbes/spacedrive\n'
        + ('\nPackages without a supplied license text:\n' + '\n'.join(missing) + '\n' if missing else '')
    )
    print(f'Collected {len(records)} package records; {len(missing)} without a supplied license text')
    if missing:
        print('\n'.join(missing))


if __name__ == '__main__':
    main()
