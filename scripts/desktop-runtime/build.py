"""Build a relocatable PostgreSQL and dev4 payload on the target CI runner."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
SERVICE = ROOT / 'native/hindsight'
WORK = Path.cwd()
DEST = WORK / 'payload'
PG = DEST / 'postgres'
BOT = DEST / 'hindsight-facts-v1-dev4'
WIN = sys.platform == 'win32'
MAC = sys.platform == 'darwin'
PY = BOT / ('python/python.exe' if WIN else 'python/bin/python3')
PY_SHA = {
    'x86_64-unknown-linux-gnu': 'ef9f5f57239a37e2b2cb0d8b46224e0d42726a6cf052eb66031674138bc35388',
    'x86_64-pc-windows-msvc': '5a58e2f6b1dae96d8c6494b9d6452ef428498a6513a6097a157a6569f7aeb489',
    'aarch64-apple-darwin': 'd9fcb9ccd4e3bc66bc775bdf595789bc5bd1a12716d2742a0f071e7f8502446f',
    'x86_64-apple-darwin': '7131faaefc67e6ac91fe6358c332997b1978e8bffc4d7f876f6c4cc9405b9be3',
}


def run(*args, cwd=WORK):
    subprocess.run(args, cwd=cwd, check=True)


def unpack(url, archive, dest, digest=None, strip=1):
    run('curl', '-fsSL', '--retry', '3', '-o', archive, url)
    if digest and hashlib.sha256(Path(archive).read_bytes()).hexdigest() != digest:
        raise ValueError(f'{archive}: unexpected archive digest')
    dest.mkdir(parents=True, exist_ok=True)
    run('tar', '-xf', archive, '--strip-components', str(strip), '-C', dest)


def memory(target):
    name = f'cpython-3.11.18%2B20261215-{target}-install_only.tar.gz'
    unpack('https://github.com/astral-sh/python-build-standalone/releases/download/20261215/' + name,
           'python.tar.gz', BOT, PY_SHA[target], strip=0)
    packages = BOT / 'python-packages'
    licenses = BOT / 'licenses'
    licenses.mkdir()
    run(PY, '-m', 'pip', 'install', '--disable-pip-version-check', '--no-compile', '--no-deps',
        '--only-binary=:all:', '--target', packages, '-r', SERVICE / 'requirements.txt',
        '--report', licenses / 'wheels.json')
    spec = json.loads((SERVICE / 'vendor-patches.json').read_text())
    source = WORK / 'hindsight'
    unpack('https://codeload.github.com/vectorize-io/hindsight/tar.gz/' + spec['upstream']['revision'],
           'hindsight.tar.gz', source)
    shutil.copy2(source / 'LICENSE', licenses / 'hindsight-LICENSE')
    shutil.copy2(ROOT / 'LICENSE', licenses / 'oneiron-LICENSE')
    shutil.copytree(source / 'hindsight-api-slim/hindsight_api', packages / 'hindsight_api')
    sys.path.insert(0, str(SERVICE))
    from vendor_patches import apply_vendor_patch
    for patch in spec['patches'] + spec['dependencyPatches']:
        rel = patch['inputPath'].removeprefix('hindsight-api-slim/hindsight_api/')
        path = BOT / rel if rel.startswith('python-packages/') else packages / 'hindsight_api' / rel
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != patch['inputSha256']:
            raise ValueError(f'dev4 patch source differs: {rel}')
        if 'replacementPath' in patch:
            data = (SERVICE / patch['replacementPath']).read_bytes()
        else:
            data, _ = apply_vendor_patch(rel, data)
        path.write_bytes(data)
    service = BOT / 'service'
    service.mkdir()
    for file in [*SERVICE.glob('pion_*.py'), SERVICE / 'vendor_patches.py', SERVICE / 'vendor-patches.json']:
        shutil.copy2(file, service)
    shutil.copy2(service / 'pion_entry.py', service / 'pion-hindsight.py')
    if MAC:
        # Some wheels (notably toktok-rs) ship universal Mach-O files.
        arch = os.uname().machine
        for file in packages.rglob('*'):
            if file.suffix in ('.so', '.dylib') and len(subprocess.check_output(['lipo', '-archs', file]).split()) > 1:
                run('lipo', file, '-thin', arch, '-output', file)
                run('codesign', '--force', '--sign', '-', file)


def database():
    src = WORK / 'pg-src'
    vector = WORK / 'vector'
    unpack('https://ftp.postgresql.org/pub/source/v18.6/postgresql-18.6.tar.bz2', 'pg.tar.bz2', src,
           '555610c24d53e4316da5b7d3fc25c279d96856d5e0e23ee308c328c5fa881d9f')
    unpack('https://codeload.github.com/pgvector/pgvector/tar.gz/f37c13f68b57d2c3472b2214fbcff699d6d34876',
           'vector.tar.gz', vector)
    if WIN:
        run('meson', 'setup', 'pg-build', src, '--prefix', PG, '--buildtype=release', '-Dauto_features=disabled',
            '-DFLEX=win_flex', '-DBISON=win_bison', '-Dlibdir=lib')
        run('meson', 'install', '-C', 'pg-build')
        run('nmake', '/F', 'Makefile.win', f'PGROOT={PG}', 'install', cwd=vector)
    else:
        run('./configure', f'--prefix={PG}', '--without-icu', '--without-readline', '--without-zlib', cwd=src)
        for directory in (src, src / 'contrib/pg_trgm', src / 'contrib/btree_gin'):
            run('make', '-s', '-j4', 'install', cwd=directory)
        run('make', '-s', '-j4', 'OPTFLAGS=', f'PG_CONFIG={PG}/bin/pg_config', 'install', cwd=vector)
    (PG / 'licenses').mkdir()
    shutil.copy2(src / 'COPYRIGHT', PG / 'licenses/PostgreSQL')
    shutil.copy2(vector / 'LICENSE', PG / 'licenses/pgvector')
    shutil.rmtree(PG / 'include')


if __name__ == '__main__':
    memory(sys.argv[1])
    database()
