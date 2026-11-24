import test from 'node:test'
import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { createHash } from 'node:crypto'
import { mkdtemp, mkdir, readFile, readdir, realpath, rm, unlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildNativeService } from '../../scripts/native-package.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url)).replace(/\/$/, '')
const cli = join(root, 'scripts/native-data-migration.mjs')
const hash = bytes => createHash('sha256').update(bytes).digest('hex')

test('guarded migration: actual TEMP profiles and packaged-layout ESM across processes', { skip: process.platform !== 'linux' }, async t => {
  const temp = await mkdtemp(join(await realpath(tmpdir()), 'pion-offline-import-'))
  t.after(() => rm(temp, { recursive: true, force: true }))
  const build = join(temp, 'service')
  const adapter = join(build, 'data-migration.mjs')
  const sourceProfile = join(temp, 'legacy')
  const targetProfile = join(temp, 'native')
  const bundlePath = join(temp, 'bundle.json')
  const home = join(temp, 'home')
  await Promise.all([mkdir(sourceProfile), mkdir(home)])
  const env = { HOME: home, XDG_CONFIG_HOME: home, XDG_DATA_HOME: home, PI_CODING_AGENT_DIR: join(home, 'sdk') }
  const node = { version: process.version, modules: process.versions.modules, platform: process.platform,
    arch: process.arch, sha256: hash(await readFile(process.execPath)) }
  const receipt = await buildNativeService({ sourceRoot: root, output: build, node, authorizeBuild: true })
  assert.ok(receipt.outputs.some(entry => entry.path === 'data-migration.mjs'))

  const theme = '"division-dark"\n'
  const questions = '{ "timeoutMinutes": 5, "extensionFlag": true }\n'
  const source = { 'pion-theme.json': theme, 'pion-questions.json': questions,
    'auth.json': 'synthetic credential sentinel\n', 'legacy.jsonl': 'synthetic session sentinel\n',
    'pion-usage-ledger.json': 'synthetic ledger sentinel\n' }
  for (const [name, contents] of Object.entries(source)) await writeFile(join(sourceProfile, name), contents)
  const call = (input, status = 0, error) => {
    const result = spawnSync(process.execPath, [cli, '--adapter-module', adapter], {
      cwd: temp, env, input: JSON.stringify(input), encoding: 'utf8', timeout: 10000
    })
    assert.ifError(result.error)
    assert.equal(result.status, status, result.stderr || result.stdout)
    if (error) assert.match(result.stderr, error)
    return result.stdout ? JSON.parse(result.stdout) : undefined
  }
  const intent = { requestId: 'fixture_import', sourceProfile, targetProfile, bundlePath }
  const preview = { ...intent, operation: 'plan-import' }
  const inspect = { ...intent, operation: 'inspect' }
  const writeIntent = { ...intent, operation: 'import' }
  await assert.rejects(readFile(bundlePath), { code: 'ENOENT' })
  const { targetProfile: _, ...exportPaths } = intent
  const exportIntent = { ...exportPaths, operation: 'export', files: ['pion-theme.json', 'pion-questions.json'],
    rendererSnapshot: { version: 1, origin: 'fixture', entries: [{ key: 'pion-theme', version: 1, kind: 'display', value: 'division-dark' }] } }
  call(exportIntent)
  const originalBundle = await readFile(bundlePath)
  const snapshot = async directory => Object.fromEntries(await Promise.all((await readdir(directory)).sort()
    .map(async name => [name, await readFile(join(directory, name), 'utf8')])) )
  const original = await snapshot(sourceProfile)
  const sourceDirectory = await readdir(temp)
  const plan = call(preview)
  assert.deepEqual(plan.domains.map(domain => domain.name), ['.pion-migration-source-bundle.json', 'pion-theme.json',
    'pion-questions.json', 'pion-renderer-import-v1.json', 'pion-native-display.json'])
  assert.equal(plan.sourceProfile, sourceProfile)
  assert.equal(plan.targetProfile, targetProfile)
  assert.equal(plan.bundleSha256, hash(originalBundle))
  assert.deepEqual(await readdir(temp), sourceDirectory)
  assert.deepEqual(await snapshot(sourceProfile), original)
  call(writeIntent, 1, /reviewed/)
  await assert.rejects(readdir(targetProfile), { code: 'ENOENT' })
  writeIntent.confirmPlanSha256 = plan.planSha256
  call({ ...writeIntent, targetProfile: join(temp, 'other') }, 1, /plan changed/)
  await writeFile(bundlePath, Buffer.concat([originalBundle, Buffer.from(' ')]))
  call(writeIntent, 1, /plan changed/)
  await writeFile(bundlePath, originalBundle)
  await writeFile(join(sourceProfile, 'pion-theme.json'), '"light"\n')
  call(writeIntent, 1, /Source differs/)
  await writeFile(join(sourceProfile, 'pion-theme.json'), theme)
  await mkdir(targetProfile)
  call(writeIntent, 1, /existing target preserved/)
  assert.deepEqual(await readdir(targetProfile), [])
  await rm(targetProfile, { recursive: true })

  // A synthetic cooperating process owns the fixture marker until stdin closes.
  const ownerScript = `import { writeFile, unlink } from 'node:fs/promises';
import { join } from 'node:path';
const marker = join(process.argv[1], '.pion-profile-writer.lock');
await writeFile(marker, 'fixture marker', { flag: 'wx' });
console.log('ready');
for await (const _ of process.stdin) {}
await unlink(marker);`
  const startWriter = async directory => {
    const proc = spawn(process.execPath, ['--input-type=module', '-e', ownerScript, directory], { env, cwd: temp })
    const closed = once(proc, 'close')
    const ready = once(proc.stdout, 'data').then(([bytes]) => bytes.toString())
    t.after(() => { proc.stdin.end(); return closed })
    assert.match(await Promise.race([ready, closed.then(() => 'not ready')]), /ready\n/)
    return async () => { proc.stdin.end(); assert.deepEqual(await closed, [0, null]) }
  }
  const releaseSource = await startWriter(sourceProfile)
  const marker = join(sourceProfile, '.pion-profile-writer.lock')
  const heldMarker = await readFile(marker)
  call(preview, 1, /lock/)
  call(writeIntent, 1, /lock/)
  assert.deepEqual(await readFile(marker), heldMarker)
  assert.deepEqual(await readdir(temp), sourceDirectory)
  await releaseSource()

  const result = call(writeIntent)
  assert.equal(result.resourceState, 'closed')
  assert.ok(result.receipts.every(({ status, publication }) => status === 'published' && publication.directorySynced && publication.fileClosed))
  const published = await snapshot(targetProfile)
  assert.equal(published['.pion-migration-source-bundle.json'], originalBundle.toString())
  assert.equal(published['pion-questions.json'], questions)
  assert.equal(published['pion-theme.json'], theme)
  for (const name of ['auth.json', 'legacy.jsonl', 'pion-usage-ledger.json', '.pion-profile-writer.lock']) assert.equal(published[name], undefined)

  // Restart: read independent receipts after the migration process exited; refuse replay.
  const restarted = call(inspect)
  assert.equal(restarted.readOnly, true)
  assert.equal(restarted.manifest.resourceState, 'unknown')
  assert.ok(restarted.observations.every(({ observed }) => observed === 'published'))
  call(writeIntent, 1, /existing target preserved/)
  assert.deepEqual(await snapshot(targetProfile), published)

  // Rollback drill: stop the isolated target writer and explicitly reopen the source
  // in another process, with both profiles and migration receipts preserved.
  const releaseTarget = await startWriter(targetProfile)
  await releaseTarget()
  const releaseRollback = await startWriter(sourceProfile)
  assert.equal(await readFile(join(sourceProfile, 'pion-theme.json'), 'utf8'), theme)
  await releaseRollback()
  assert.deepEqual(await snapshot(sourceProfile), original)
  assert.deepEqual(await snapshot(targetProfile), published)
  assert.deepEqual(await readdir(home), [])
})
