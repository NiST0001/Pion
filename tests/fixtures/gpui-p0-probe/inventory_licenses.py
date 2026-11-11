#!/usr/bin/env python3
"""Inventory the existing P0 crate cache, offline and without extracting archives."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import tarfile
import tomllib

HERE = Path(__file__).resolve().parent
REGISTRY_ID = 'index.crates.io-1949cf8c6b5b557f'
REGISTRY_SOURCE = 'registry+https://github.com/rust-lang/crates.io-index'
INPUTS = ('licenses-linux.json', 'licenses-windows.json', 'licenses-macos-arm64.json', 'licenses-macos-x64.json')
LICENSE = re.compile(r'(?i)(license|licence|copying|notice|copyright|unlicense)')
FONT = {'.ttf', '.otf', '.ttc', '.otc', '.woff', '.woff2', '.pfb', '.pfa', '.bdf'}
IMAGE = {'.svg', '.png', '.jpg', '.jpeg', '.gif', '.webp', '.ico', '.icns', '.bmp'}
SHADER = {'.wgsl', '.glsl', '.vert', '.frag', '.geom', '.comp', '.metal', '.hlsl', '.spv', '.dxil'}
VENDOR_DIR = re.compile(r'(?i)^(vendor|vendored|third[-_]?party|3rd[-_]?party|external|extern|deps)$')
ASSET_DIR = re.compile(r'(?i)^(assets?|icons?|fonts?|shaders?)$')


def digest(data):
    return hashlib.sha256(data).hexdigest()


def classify(path):
    p = PurePosixPath(path)
    parts = p.parts
    result = []
    if LICENSE.search(p.name):
        result.append('license_notice_candidate')
    if any(VENDOR_DIR.fullmatch(part) for part in parts[:-1]):
        result.append('vendor_path_candidate')
    suffix = p.suffix.lower()
    if suffix in FONT:
        result.append('font_candidate')
    if suffix in IMAGE:
        result.append('image_icon_candidate')
    if suffix in SHADER:
        result.append('shader_candidate')
    if any(ASSET_DIR.fullmatch(part) for part in parts[:-1]):
        result.append('asset_directory_candidate')
    return result


def record(path, data):
    return {'path': path, 'sha256': digest(data), 'kinds': classify(path)}


def manifest(data):
    try:
        p = tomllib.loads(data.decode('utf-8')).get('package', {})
        return {'name': p.get('name'), 'version': p.get('version'),
                'license': p.get('license'), 'license_file': p.get('license-file')}
    except (ValueError, UnicodeError) as e:
        return {'error': str(e)}


def source_scan(directory):
    if not directory.is_dir():
        return {'status': 'missing', 'files': [], 'special_entries': [], 'manifest': None}
    files, specials, manifest_data, errors = [], [], None, []
    for root, dirs, names in os.walk(directory, followlinks=False, onerror=lambda e: errors.append(str(e))):
        dirs.sort(); names.sort()
        for name in list(dirs):
            p = Path(root) / name
            if p.is_symlink():
                specials.append({'path': p.relative_to(directory).as_posix(), 'type': 'symlink_directory'})
                dirs.remove(name)
        for name in names:
            p = Path(root) / name
            rel = p.relative_to(directory).as_posix()
            if p.is_symlink() or not p.is_file():
                specials.append({'path': rel, 'type': 'symlink' if p.is_symlink() else 'special'})
                continue
            if classify(rel) or rel == 'Cargo.toml':
                try:
                    data = p.read_bytes()
                    if rel == 'Cargo.toml':
                        manifest_data = manifest(data)
                    if classify(rel):
                        files.append(record(rel, data))
                except OSError as e:
                    errors.append(f'{rel}: {e}')
    return {'status': 'error' if errors else 'present', 'files': sorted(files, key=lambda x: x['path']),
            'special_entries': sorted(specials, key=lambda x: x['path']), 'manifest': manifest_data, 'errors': errors}


def archive_scan(path, prefix, expected):
    if not path.is_file():
        return {'status': 'missing', 'sha256': None, 'checksum_matches': None, 'files': [], 'special_entries': [], 'manifest': None}
    try:
        data = path.read_bytes()
    except OSError as e:
        return {'status': 'error', 'sha256': None, 'checksum_matches': None, 'files': [],
                'special_entries': [], 'manifest': None, 'errors': [str(e)]}
    archive_hash = digest(data)
    files, specials, errors, seen, manifest_data = [], [], [], set(), None
    try:
        with tarfile.open(path, 'r:gz') as tar:
            for member in tar:
                name = member.name
                if not name.startswith(prefix + '/'):
                    errors.append(f'unexpected archive path: {name}')
                    continue
                rel = name[len(prefix) + 1:]
                if not rel or '..' in PurePosixPath(rel).parts or rel.startswith('/'):
                    errors.append(f'unsafe archive path: {name}')
                    continue
                if rel in seen:
                    errors.append(f'duplicate archive path: {rel}')
                    continue
                seen.add(rel)
                if member.isdir():
                    continue
                if not member.isfile():
                    specials.append({'path': rel, 'type': str(member.type)})
                    continue
                if classify(rel) or rel == 'Cargo.toml':
                    stream = tar.extractfile(member)
                    if stream is None:
                        errors.append(f'unreadable archive member: {rel}')
                        continue
                    content = stream.read()
                    if rel == 'Cargo.toml':
                        manifest_data = manifest(content)
                    if classify(rel):
                        files.append(record(rel, content))
    except (OSError, tarfile.TarError, EOFError) as e:
        errors.append(str(e))
    return {'status': 'error' if errors else 'present', 'sha256': archive_hash,
            'checksum_matches': archive_hash == expected if expected else None,
            'files': sorted(files, key=lambda x: x['path']),
            'special_entries': sorted(specials, key=lambda x: x['path']), 'manifest': manifest_data, 'errors': errors}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--registry', type=Path, default=Path('/tmp/pion-gpui-p0.c2w4nWKX/cargo/registry'))
    ap.add_argument('--output', type=Path, required=True)
    args = ap.parse_args()
    packages, inputs = {}, []
    for filename in INPUTS:
        raw = (HERE / filename).read_bytes()
        graph = json.loads(raw)
        inputs.append({'file': filename, 'sha256': digest(raw), 'target': graph['target'], 'host': graph['host'],
                       'lock_sha256': graph['lock_sha256'], 'package_count': len(graph['packages'])})
        if len(graph['packages']) != graph['third_party_packages']:
            raise ValueError(f'package count mismatch: {filename}')
        for item in graph['packages']:
            key = (item['name'], item['version'], item['source'])
            old = packages.setdefault(key, {'declaration': item, 'targets': []})
            if old['declaration'] != item:
                raise ValueError(f'inconsistent package declaration: {key}')
            if graph['target'] in old['targets']:
                raise ValueError(f'duplicate package: {key} {graph["target"]}')
            old['targets'].append(graph['target'])
    results = []
    for (name, version, source), value in sorted(packages.items()):
        stem = f'{name}-{version}'
        if source != REGISTRY_SOURCE or '/' in stem or '\\' in stem or stem in ('.', '..'):
            results.append({**value['declaration'], 'targets': sorted(value['targets']), 'status': 'unsupported_source'})
            continue
        extracted = source_scan(args.registry / 'src' / REGISTRY_ID / stem)
        archive = archive_scan(args.registry / 'cache' / REGISTRY_ID / (stem + '.crate'), stem, value['declaration'].get('checksum_sha256'))
        a = {x['path']: x['sha256'] for x in archive['files']}
        s = {x['path']: x['sha256'] for x in extracted['files']}
        comparison = None
        if extracted['status'] == archive['status'] == 'present':
            comparison = [{'path': p, 'extracted_sha256': s.get(p), 'archive_sha256': a.get(p)}
                          for p in sorted(s.keys() | a.keys()) if s.get(p) != a.get(p)]
        results.append({**value['declaration'], 'targets': sorted(value['targets']),
                        'extracted': extracted, 'archive': archive, 'selected_file_differences': comparison,
                        'no_license_notice_candidates_in_extracted': not any('license_notice_candidate' in x['kinds'] for x in extracted['files']) if extracted['status'] == 'present' else None,
                        'no_license_notice_candidates_in_archive': not any('license_notice_candidate' in x['kinds'] for x in archive['files']) if archive['status'] == 'present' else None})
    output = {'schema': 1, 'registry_layout': f'src|cache/{REGISTRY_ID}/<name>-<version>',
              'method': 'Filename/path candidates only; selected files hashed separately in extracted tree and archive. No extraction or network.',
              'inputs': inputs, 'packages': results}
    args.output.write_text(json.dumps(output, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()
