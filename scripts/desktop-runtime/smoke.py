"""Exercise the relocated payload on an ephemeral runner without a user profile or model."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

root = Path(sys.argv[1]).resolve()
pg = root / 'postgres'
bot = root / 'hindsight-facts-v1-dev4'
python = bot / ('python/python.exe' if os.name == 'nt' else 'python/bin/python3')
subprocess.run([python, '-I', '-S', '-B', '-c', '''
import sys
from pathlib import Path
root = Path(sys.argv[1])
sys.path[:0] = [str(root / name) for name in ('desktop', 'service', 'python-packages')]
import asyncpg, numpy, sqlalchemy, pgvector, toktok, pion_runtime
from pion_migrations import verify_migration_tree
print(verify_migration_tree(root / 'python-packages/hindsight_api/alembic', lambda: None))
''', bot], check=True)

env = dict(os.environ, LC_ALL='C', PATH=str(pg / 'bin') + os.pathsep + os.environ['PATH'])
if os.name != 'nt':
    env['DYLD_LIBRARY_PATH' if sys.platform == 'darwin' else 'LD_LIBRARY_PATH'] = str(pg / 'lib')


def run(program, *args):
    subprocess.run([pg / 'bin' / (program + ('.exe' if os.name == 'nt' else '')), *args], env=env, check=True)


with tempfile.TemporaryDirectory() as tmp:
    data = Path(tmp) / 'db'
    run('initdb', '-D', data, '-U', 'oneiron', '-A', 'trust', '--no-locale', '-E', 'UTF8')
    run('pg_ctl', '-D', data, '-l', Path(tmp) / 'server.log', '-o', '-h 127.0.0.1 -p 55432', '-w', 'start')
    try:
        run('psql', '-X', '-h', '127.0.0.1', '-p', '55432', '-U', 'oneiron', '-d', 'postgres', '-v', 'ON_ERROR_STOP=1',
            '-c', 'CREATE EXTENSION vector; CREATE EXTENSION pg_trgm; CREATE EXTENSION btree_gin; SELECT extname,extversion FROM pg_extension;')
    finally:
        run('pg_ctl', '-D', data, '-m', 'fast', '-w', 'stop')
