// Synthetic PE / Mach-O headers. Only the tiny pipe fixture runs on the host Python.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { once } from 'node:events'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { stageDesktopRuntime } from '../../scripts/desktop-runtime/prepare.mjs'

// Keep the dev4 adaptation points literal. No database, network or model imports.
const entry = `import asyncio, sys
from pathlib import Path

async def run(*args):
    from pion_rpc import echo
    echo()

def main():
    root = Path(__file__).resolve().parent.parent
    sys.path[:0]=[str(Path(__file__).resolve().parent),str(root/'python-packages')]
    import resource
    resource.setrlimit(resource.RLIMIT_AS,(6*1024**3,6*1024**3))
    initial={'configuration':{}}
    control=current=state=None
    def audit(event,args):
        if event in ('socket.bind','socket.connect'):raise PermissionError(event)
    sys.addaudithook(audit)
    try:return asyncio.run(run(root,initial['configuration'],control,current,state))
    finally:
        pass
main()
`
const rpc = `import os, stat
def echo():
    for fd in (3,4):
        mode = os.fstat(fd).st_mode
        assert stat.S_ISSOCK(mode) or stat.S_ISFIFO(mode)
        os.set_blocking(fd, True)
    os.write(3, os.read(4, 5))
    os.close(3)
    assert os.read(4, 1) == b''
`
const migrations = `import os
def paths(root):
    for path in sorted(root.rglob('*')):
        fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
        os.close(fd)
        yield str(path.relative_to(root))
`

function fixture(t, platform) {
  const root = mkdtempSync(join(tmpdir(), 'Oneiron 智能体 '))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const runtime = join(root, 'target root'), postgres = join(root, 'PG'), hindsight = join(root, 'dev4')
  const stage = join(runtime, 'runtime-assets/stage2')
  const windows = platform === 'win32'
  const arch = windows ? 'x64' : 'arm64'
  const bytes = Buffer.alloc(128)
  if (windows) {
    bytes.write('MZ'); bytes.writeUInt32LE(64, 60); bytes.write('PE\0\0', 64); bytes.writeUInt16LE(0x8664, 68)
  } else {
    bytes.writeUInt32LE(0xfeedfacf); bytes.writeUInt32LE(0x0100000c, 4)
  }
  function put(dir, name, content = 'fixture') {
    const path = join(dir, name)
    mkdirSync(dirname(path), { recursive: true })
    writeFileSync(path, content)
  }
  put(runtime, 'metadata/node-probe.json', '\uFEFF' + JSON.stringify({ platform, arch, version: 'v24.1.0', modules: '137', sha256: 'a'.repeat(64) }))
  for (const name of ['initdb', 'pg_ctl', 'postgres']) put(postgres, `bin/${name}${windows ? '.exe' : ''}`, bytes)
  const share = windows ? 'share' : 'share/postgresql@18'
  const lib = windows ? 'lib' : 'lib/postgresql@18'
  put(postgres, `${share}/postgres.bki`)
  for (const [name, version] of [['vector', '0.8.7'], ['pg_trgm', '1.6'], ['btree_gin', '1.3']]) {
    put(postgres, `${lib}/${name}.${windows ? 'dll' : name === 'btree_gin' ? 'dylib' : 'so'}`, bytes)
    put(postgres, `${share}/extension/${name}.control`, `default_version = '${version}'`)
    put(postgres, `${share}/extension/${name}--1.0.sql`)
    put(postgres, `${share}/extension/${name}--1.0--1.1.sql`)
  }
  put(postgres, 'licenses/pgvector-LICENSE')
  put(postgres, 'data/PG_VERSION')
  put(hindsight, windows ? 'python/python.exe' : 'python/bin/python3', bytes)
  put(hindsight, 'python-packages/hindsight_api/__init__.py')
  put(hindsight, 'python-packages/hindsight_api/alembic/env.py')
  put(hindsight, `python-packages/asyncpg/module.${windows ? 'pyd' : 'so'}`, bytes)
  put(hindsight, 'service/pion-hindsight.py', entry)
  put(hindsight, 'service/pion_rpc.py', rpc)
  put(hindsight, 'service/pion_migrations.py', migrations)
  put(hindsight, 'service/pion_runtime.py')
  put(hindsight, 'licenses/dependency-notices.json', '{}')
  put(hindsight, 'home/settings.json', '{}')
  return { root, stage, runtime, postgres, hindsight, bytes }
}

test('Windows CLI collects only explicitly selected PostgreSQL assets, leaving dev4 and database data out', t => {
  const { root, runtime, postgres, stage, bytes } = fixture(t, 'win32')
  // Mind mode only creates the vector extension.
  for (const name of ['pg_trgm', 'btree_gin']) rmSync(join(postgres, 'lib', name + '.dll'))
  const cli = fileURLToPath(new URL('../../scripts/desktop-runtime/prepare.mjs', import.meta.url))
  const output = execFileSync(process.execPath, [cli, '--runtime', runtime, '--postgres', postgres], {
    cwd: root, encoding: 'utf8', env: { HOME: root, USERPROFILE: root, PION_BOT_RUNTIME_ROOT: root,
      ...(process.platform === 'win32' && { SystemRoot: process.env.SystemRoot }) }
  })
  assert.match(output, /win32-x64/)
  for (const path of ['bin/initdb.exe', 'bin/pg_ctl.exe', 'bin/postgres.exe', 'lib/vector.dll']) {
    assert.deepEqual(readFileSync(join(stage, 'postgres', path)), bytes)
  }
  assert.ok(existsSync(join(stage, 'postgres/licenses/pgvector-LICENSE')))
  assert.ok(!existsSync(join(stage, 'postgres/data')))
  assert.ok(!existsSync(join(stage, 'hindsight-facts-v1-dev4')))
  assert.throws(() => stageDesktopRuntime({ runtime, postgres }), { code: 'EEXIST' })
})

test('macOS preserves versioned PostgreSQL paths, relative links and the bundled dev4 service', t => {
  const fixturePaths = fixture(t, 'darwin')
  const { stage, postgres, bytes } = fixturePaths
  if (process.platform !== 'win32') symlinkSync('vector.so', join(postgres, 'lib/postgresql@18/link.so'))
  assert.deepEqual(stageDesktopRuntime(fixturePaths), { stage, platform: 'darwin', arch: 'arm64' })
  if (process.platform !== 'win32') assert.equal(readlinkSync(join(stage, 'postgres/lib/postgresql@18/link.so')), 'vector.so')
  assert.ok(existsSync(join(stage, 'postgres/share/postgresql@18/extension/btree_gin--1.0--1.1.sql')))
  const dev4 = join(stage, 'hindsight-facts-v1-dev4')
  assert.deepEqual(readFileSync(join(dev4, 'python/bin/python3')), bytes)
  for (const path of ['python-packages/hindsight_api/__init__.py', 'service/pion-hindsight.py', 'licenses/dependency-notices.json']) {
    assert.ok(existsSync(join(dev4, path)), path)
  }
  assert.ok(!existsSync(join(dev4, 'home')))
  assert.doesNotMatch(readFileSync(join(dev4, 'desktop/pion-hindsight.py'), 'utf8'), /import resource/)
  assert.ok(!existsSync(join(dev4, 'desktop/pion_rpc.py')))
})

test('Windows generates a separate dev4 overlay and preserves the original package', t => {
  const options = fixture(t, 'win32')
  stageDesktopRuntime(options)
  const bundle = join(options.stage, 'hindsight-facts-v1-dev4')
  for (const [file, original] of [['pion-hindsight.py', entry], ['pion_rpc.py', rpc], ['pion_migrations.py', migrations]]) {
    for (const root of [options.hindsight, bundle]) assert.equal(readFileSync(join(root, 'service', file), 'utf8'), original)
  }
  const overlay = name => readFileSync(join(bundle, 'desktop', name), 'utf8')
  const main = overlay('pion-hindsight.py')
  assert.doesNotMatch(main, /import resource|setrlimit/)
  assert.match(main, /runner\.get_loop\(\)\s+sys\.addaudithook\(audit\)/)
  assert.match(overlay('pion_rpc.py'), /msvcrt\.setmode\(fd, os\.O_BINARY\)/)
  const migration = overlay('pion_migrations.py')
  assert.match(migration, /path\.parts/)
  assert.match(migration, /path\.relative_to\(root\)\.as_posix\(\)/)
  assert.doesNotMatch(migration, /O_NOFOLLOW|O_NONBLOCK/)
})

test('the host Python fixture round-trips binary bytes through inherited descriptors 3 and 4', async t => {
  const windows = process.platform === 'win32'
  const options = fixture(t, windows ? 'win32' : 'darwin')
  const { stage } = stageDesktopRuntime(options)
  const file = join(stage, 'hindsight-facts-v1-dev4/desktop/pion-hindsight.py')
  const child = spawn(windows ? 'python.exe' : 'python3', ['-I', '-S', '-B', file], {
    cwd: options.root, stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'], windowsHide: true,
    env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, HOME: options.root, USERPROFILE: options.root }
  })
  const chunks = [], bytes = Buffer.from([0, 13, 10, 26, 255])
  let stderr = ''
  child.stderr.on('data', chunk => { stderr += chunk })
  child.stdio[3].on('data', chunk => chunks.push(chunk))
  child.stdio[4].end(bytes, () => child.stdio[4].destroy())
  const [code] = await once(child, 'close')
  assert.equal(code, 0, stderr)
  assert.deepEqual(Buffer.concat(chunks), bytes)
})

test('missing install files and wrong target binaries identify the offending component before staging', t => {
  const options = fixture(t, 'win32')
  for (const [dir, file, pattern] of [
    [options.postgres, 'bin/pg_ctl.exe', /pg_ctl\.exe/],
    [options.postgres, 'share/extension/vector.control', /vector\.control/],
    [options.postgres, 'share/extension/pg_trgm--1.0.sql', /pg_trgm--/],
    [options.postgres, 'lib/btree_gin.dll', /btree_gin\.dll/],
    [options.hindsight, 'service/pion-hindsight.py', /pion-hindsight\.py/]
  ]) {
    const path = join(dir, file), original = readFileSync(path)
    rmSync(path)
    assert.throws(() => stageDesktopRuntime(options), pattern)
    assert.ok(!existsSync(options.stage))
    writeFileSync(path, original)
  }
  const control = join(options.postgres, 'share/extension/vector.control')
  writeFileSync(control, `default_version = '0.8.5'`)
  assert.throws(() => stageDesktopRuntime(options), /vector\.control.*0\.8\.7/)
  writeFileSync(control, `default_version = '0.8.7'`)
  const wrongArch = Buffer.from(options.bytes)
  wrongArch.writeUInt16LE(0xaa64, 68)
  writeFileSync(join(options.hindsight, 'python-packages/asyncpg/module.pyd'), wrongArch)
  assert.throws(() => stageDesktopRuntime(options), /module\.pyd: Binary target mismatch/)
  writeFileSync(join(options.hindsight, 'python/python.exe'), wrongArch)
  assert.throws(() => stageDesktopRuntime(options), /python\.exe: Binary target mismatch/)
  assert.ok(!existsSync(options.stage))
})
