import test from 'node:test'
import assert from 'node:assert/strict'
import { createNativeInstaller } from '../../scripts/native-install.mjs'
import { main } from '../../scripts/native-install-cli.mjs'
import { spawnSync } from 'node:child_process'
import { constants } from 'node:fs'
import * as fs from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { NATIVE_ENTRIES, RELEASE_BLOCKERS, requiredSdkFiles, sha256, validateNativeManifest } from '../../scripts/native-package.mjs'

const options = { candidate: '/candidate', prefix: '/native', installationId: 'v1', legacyRoot: '/legacy', userData: '/profile', sdkAgentDir: '/sdk', actualHome: '/home/user', cwd: '/project', mode: 'read-only' }

test('construction and unsupported plan perform no IO', async () => {
  const io = new Proxy({}, { get() { throw new Error('unexpected IO') } })
  const installer = createNativeInstaller({ io, platform: 'darwin' })
  assert.equal((await installer.inspect(options)).status, 'unsupported')
  await assert.rejects(installer.install(options))
})
test('unsafe roots and identifiers are refused before IO', async () => {
  const installer = createNativeInstaller({ io: {}, platform: 'linux' })
  await assert.rejects(installer.install({ ...options, prefix: '/candidate/child' }))
  await assert.rejects(installer.inspect({ ...options, installationId: '../old' }))
})
test('authorization precedes config read', async () => {
  let read = false
  await assert.rejects(main(['--install', '--config', '/config.json'], { readFile: async () => { read = true } }))
  assert.equal(read, false)
})
test('CLI defaults to plan and preserves existing installations', async () => {
  const calls = []
  const installer = { inspect: async value => { calls.push(value); return { release: 'blocked' } }, install: () => { throw new Error('unexpected write') } }
  assert.deepEqual(await main(['--config', '/config.json'], { readFile: async () => JSON.stringify(options), installer }), { release: 'blocked' })
  assert.deepEqual(calls, [options])
})
test('uninstall remains Linux-only and rejects unsupported platforms before IO', async () => {
  const io = new Proxy({}, { get() { throw new Error('unexpected IO') } })
  await assert.rejects(createNativeInstaller({ platform: 'win32', io }).uninstall(options), /maintenance refused/)
})

// All paths and descriptors below are synthetic; no filesystem operations occur.
function maintenanceIO({ lockError, lockCloseError, prefixFile = false } = {}) {
  const calls = []
  let lockCloses = 0
  const stat = directory => ({ isDirectory: () => directory, isSymbolicLink: () => false })
  const io = {
    lstat: async path => { calls.push(['lstat', path]); return stat(!(prefixFile && path === options.prefix)) },
    realpath: async path => path,
    mkdir: async path => { calls.push(['mkdir', path]); throw Object.assign(new Error('exists'), { code: 'EEXIST' }) },
    open: async (path, flags) => {
      calls.push(['open', path, flags])
      if (path.endsWith('.native-maintenance.lock')) {
        if (lockError) throw Object.assign(new Error('exists'), { code: 'EEXIST' })
        return { writeFile: async () => {}, sync: async () => {}, stat: async () => ({ dev: 1, ino: 2 }),
          close: async () => { lockCloses++; if (lockCloseError) throw new Error('close unknown') } }
      }
      return { sync: async () => {}, close: async () => {} }
    },
    unlink: async path => { calls.push(['unlink', path]) },
  }
  return { io, calls, lockCloses: () => lockCloses }
}
const candidateOK = async () => ({ status: 'candidate-bytes-checked', manifest: { platform: 'linux', arch: process.arch, files: [] } })

test('pending maintenance rejects another action before checking or touching its paths', async () => {
  let release, entered
  const gate = new Promise(resolve => { release = resolve })
  const started = new Promise(resolve => { entered = resolve })
  const mock = maintenanceIO({ lockError: true })
  let checks = 0
  const installer = createNativeInstaller({ io: mock.io, platform: 'linux', checkCandidate: async () => {
    checks++; entered(); await gate; return candidateOK()
  } })
  const first = installer.install(options)
  await started
  await assert.rejects(installer.uninstall(options))
  assert.equal(checks, 1)
  release()
  await assert.rejects(first)
  assert.equal(mock.calls.filter(([op]) => op === 'unlink').length, 0)
})

test('existing maintenance lock is retained without reading PID or unlinking', async () => {
  const mock = maintenanceIO({ lockError: true })
  const installer = createNativeInstaller({ io: mock.io, platform: 'linux', checkCandidate: candidateOK })
  await assert.rejects(installer.upgrade(options), { code: 'EEXIST' })
  assert.equal(mock.calls.filter(([op]) => op === 'unlink').length, 0)
  const locks = mock.calls.filter(([op, path]) => op === 'open' && path.endsWith('.native-maintenance.lock'))
  assert.equal(locks.length, 1)
  assert.ok(locks[0][2] & constants.O_EXCL)
})

test('bad candidate and conflicting prefix preserve existing entries', async () => {
  const bad = maintenanceIO()
  const installer = createNativeInstaller({ io: bad.io, platform: 'linux', checkCandidate: async () => ({ status: 'invalid' }) })
  await assert.rejects(installer.install(options))
  assert.equal(bad.calls.some(([op]) => op === 'mkdir' || op === 'unlink'), false)
  const conflict = maintenanceIO({ prefixFile: true })
  await assert.rejects(createNativeInstaller({ io: conflict.io, platform: 'linux', checkCandidate: candidateOK }).install(options))
  assert.equal(conflict.calls.some(([op]) => op === 'unlink'), false)
  assert.equal(conflict.calls.some(([op, path]) => op === 'open' && path.endsWith('.native-maintenance.lock')), false)
})

test('different candidate architecture refuses application before creating the prefix or lock', async () => {
  const mock = maintenanceIO()
  const installer = createNativeInstaller({ io: mock.io, platform: 'linux', arch: 'arm64', checkCandidate: async () => ({
    status: 'candidate-bytes-checked', manifest: { platform: 'linux', arch: 'x64' }
  }) })
  await assert.rejects(installer.install(options))
  assert.equal(mock.calls.some(([op]) => op === 'mkdir' || op === 'open'), false)
})

test('unknown lock close keeps lock and descriptor; later calls refuse without retry', async () => {
  const mock = maintenanceIO({ lockCloseError: true })
  const installer = createNativeInstaller({ io: mock.io, platform: 'linux', checkCandidate: candidateOK })
  await assert.rejects(installer.install(options), { closeUnknown: true })
  const count = mock.calls.length
  await assert.rejects(installer.upgrade(options))
  assert.equal(mock.calls.length, count)
  assert.equal(mock.lockCloses(), 1)
  assert.equal(mock.calls.some(([op]) => op === 'unlink'), false)
})

const manifestName = 'native-runtime.manifest.json'
const migrationEntry = 'service/data-migration.mjs'
const migrationFixture = `throw new Error('Uninstall must not execute candidate code')\n`

async function put(path, bytes, mode) {
  await fs.mkdir(dirname(path), { recursive: true })
  await fs.writeFile(path, bytes, { mode, flag: 'wx' })
}

async function syntheticPackage(root, sdkVersion) {
  const entries = Object.fromEntries(Object.keys(NATIVE_ENTRIES).map(name => [name, `service/${name}.mjs`]))
  const files = []
  for (const [path, component] of [
    ['bin/pion-native', 'gpui'], ['node/bin/node', 'node'],
    ...Object.values(entries).map(path => [path, 'service']),
    ...requiredSdkFiles(sdkVersion).map(path => [path, 'sdk']),
    ...['node-probe', 'bundle-receipt', 'production-dependencies', 'rust-dependencies', 'license-evidence'].map(name => [`metadata/${name}.json`, 'metadata'])
  ]) {
    const bytes = Buffer.from(path === migrationEntry ? migrationFixture : `inert fixture: ${path}\n`)
    const executable = ['gpui', 'node'].includes(component)
    await put(join(root, path), bytes, executable ? 0o700 : 0o600)
    files.push({ path, component, executable, size: bytes.length, sha256: sha256(bytes),
      version: component === 'node' ? 'v24.1.0' : sdkVersion, license: 'MIT', provenance: 'synthetic fixture' })
  }
  const manifest = { schemaVersion: 2, platform: 'linux', arch: 'x64', entries, files,
    node: { platform: 'linux', arch: 'x64', version: 'v24.1.0', modules: '137', sha256: files[1].sha256 },
    sdk: { version: sdkVersion, hostPatchVersion: 1 }, pty: { status: 'unavailable' }, release: 'blocked', blockers: [...RELEASE_BLOCKERS] }
  await put(join(root, manifestName), JSON.stringify(manifest))
  return manifest
}

// Replace only release packaging (ELF, pinned SDK, licence evidence). The maintenance
// lock, launcher generation, inventory, unlink and receipt use real IO.
async function checkFixture(root) {
  const manifest = validateNativeManifest(JSON.parse(await fs.readFile(join(root, manifestName))))
  const entries = await fs.readdir(root, { recursive: true, withFileTypes: true })
  assert.deepEqual(entries.filter(item => !item.isDirectory()).map(item => join(item.parentPath, item.name)).sort(),
    [manifestName, ...manifest.files.map(file => file.path)].map(path => join(root, path)).sort())
  for (const file of manifest.files) {
    const path = join(root, file.path)
    assert.ok((await fs.lstat(path)).isFile())
    assert.equal(sha256(await fs.readFile(path)), file.sha256)
  }
  return { status: 'candidate-bytes-checked', manifest }
}
async function prepareFixture({ output, files, ...manifest }) {
  await fs.mkdir(output)
  for (const { path, source, executable } of files) {
    await put(join(output, path), await fs.readFile(source), executable ? 0o700 : 0o600)
  }
  await put(join(output, manifestName), JSON.stringify({ ...manifest, files: files.map(({ source, ...file }) => file) }))
}

const missing = path => assert.rejects(fs.lstat(path), { code: 'ENOENT' })
async function isolatedFixture(t, { sdkVersion = '1.4.0', ...overrides } = {}) {
  const root = await fs.mkdtemp(join(await fs.realpath(tmpdir()), 'pion-native-maintenance-'))
  t.after(() => fs.rm(root, { force: true, recursive: true }))
  const cfg = { ...options, candidate: join(root, 'candidate'), prefix: join(root, 'xdg-data', "native's prefix"),
    actualHome: join(root, 'home'), legacyRoot: join(root, 'legacy'), cwd: join(root, 'project'),
    userData: join(root, 'xdg-config', 'profile'), sdkAgentDir: join(root, 'xdg-state', 'sdk') }
  const manifest = await syntheticPackage(cfg.candidate, sdkVersion)
  const preserved = new Map([
    [join(cfg.userData, 'settings.json'), 'fixture settings'],
    [join(cfg.sdkAgentDir, 'auth.json'), 'fixture credentials'],
    [join(cfg.sdkAgentDir, 'sessions', 'session.jsonl'), 'fixture session'],
    [join(cfg.legacyRoot, 'Partitions', 'guest', 'state'), 'fixture legacy data'],
    [join(root, 'xdg-data', 'applications', 'pion.desktop'), 'fixture desktop entry'],
    [join(cfg.actualHome, '.local', 'bin', 'pion'), 'fixture default launcher'],
    [join(cfg.prefix, 'bin', 'unrelated'), 'unrelated program']
  ])
  for (const [path, bytes] of preserved) await put(path, bytes)
  await fs.mkdir(cfg.cwd)
  const installer = createNativeInstaller({ arch: 'x64', checkCandidate: checkFixture, prepareCandidate: prepareFixture, ...overrides })
  const config = join(root, 'maintenance.json')
  const cli = async (action, binding = cfg) => {
    await fs.writeFile(config, JSON.stringify(binding))
    return main([`--${action}`, ...(action === 'plan' ? [] : ['--authorize-local-maintenance']), '--config', config], { installer })
  }
  return { cfg, manifest, preserved, cli, marker: join(cfg.userData, '.pion-profile-writer.lock'),
    receipt: join(cfg.prefix, 'uninstalled-v1.json') }
}

const linuxOnly = { skip: process.platform !== 'linux' }
test('local Electron output sync admits only the build trees and clears stale staging copies', linuxOnly, async t => {
  // Exercise only the rsync argv on synthetic trees; never execute the installer script.
  const script = await fs.readFile(new URL('../../scripts/install-local.sh', import.meta.url), 'utf8')
  const copy = script.replace(/\\\r?\n/g, ' ').match(/^rsync (.+) out\/ "\$APP_DIR\/out\/"$/m)
  assert.ok(copy, 'expected one bounded output sync command')
  const args = copy[1].trim().split(/\s+/).map(arg => arg.replaceAll("'", ''))
  const root = await fs.mkdtemp(join(await fs.realpath(tmpdir()), 'pion-local-sync-'))
  t.after(() => fs.rm(root, { force: true, recursive: true }))
  const source = join(root, 'source', 'out'), home = join(root, 'home')
  const target = join(home, '.local/share/pion/app/out')
  const generated = ['main/index.js', 'preload/index.js', 'renderer/assets/chunk.js']
  const excluded = ['.pion-native-build-active/main/index.js', 'main/.pion-native-build-nested/data', 'unexpected/asset.js', 'scratch.js']
  for (const file of [...generated, ...excluded]) await put(join(source, file), file)
  await put(join(target, '.pion-native-build-stale/main/index.js'), 'old staged build')
  await put(join(target, 'main/obsolete.js'), 'old generated output')
  const sibling = join(target, '..', 'unrelated.txt')
  await put(sibling, 'outside out')
  const result = spawnSync('rsync', [...args, '--', `${source}/`, `${target}/`], {
    env: { PATH: process.env.PATH, HOME: home, XDG_DATA_HOME: join(home, '.local/share') }, encoding: 'utf8'
  })
  if (result.error?.code === 'ENOENT') return t.skip('rsync unavailable')
  assert.equal(result.status, 0, result.stderr)
  for (const file of generated) assert.equal(await fs.readFile(join(target, file), 'utf8'), file)
  for (const file of [...excluded, '.pion-native-build-stale', 'main/obsolete.js']) await missing(join(target, file))
  for (const file of excluded) assert.equal(await fs.readFile(join(source, file), 'utf8'), file)
  assert.equal(await fs.readFile(sibling, 'utf8'), 'outside out')
})

test('installed interactive launcher preserves an explicit notification helper as one argument without probing it', linuxOnly, async t => {
  const { cfg, cli } = await isolatedFixture(t, { sdkVersion: '1.5.2' })
  const notificationExecutable = '/fixture/notify helper'
  await assert.rejects(cli('plan', { ...cfg, notificationExecutable }), /Read-only launch excludes system helpers/)
  const installed = await cli('install', { ...cfg, mode: 'interactive', notificationExecutable })
  const launcher = await fs.readFile(installed.launcher, 'utf8')
  assert.ok(launcher.includes("'--notification-executable' '/fixture/notify helper'"))
  assert.ok(launcher.includes('DBUS_SESSION_BUS_ADDRESS'))
  assert.ok(launcher.includes("'--catalog-coding-root'"))
  assert.ok(launcher.includes("'--catalog-ai-root'"))
})

test('isolated CLI lifecycle removes only the chosen offline version and leaves profile markers alone', linuxOnly, async t => {
  const { cfg, manifest, preserved, cli, marker, receipt } = await isolatedFixture(t)
  const newer = { ...cfg, installationId: 'v2' }
  const plan = await cli('plan')
  await missing(plan.version)
  await put(marker, 'unknown writer')
  preserved.set(marker, 'unknown writer')
  const original = await cli('install')
  const upgrade = await cli('upgrade', newer)
  assert.equal(original.status, 'installed')
  assert.equal(upgrade.status, 'installed')
  const inventory = await fs.readFile(plan.inventory)
  const ownFiles = [original.launcher, ...[manifestName, ...manifest.files.map(file => file.path)].map(path => join(original.version, path))]
  const before = await Promise.all(ownFiles.map(path => fs.readFile(path)))
  assert.ok((await fs.stat(original.launcher)).mode & 0o100)
  assert.ok((await fs.stat(join(original.version, 'bin/pion-native'))).mode & 0o100)
  assert.match(before[0].toString(), /env -i/)
  for (const path of [upgrade.launcher, join(cfg.prefix, 'inventory-v2.json'),
    ...[manifestName, ...manifest.files.map(file => file.path)].map(path => join(upgrade.version, path))]) {
    preserved.set(path, await fs.readFile(path, 'utf8'))
  }

  // Removal depends on installed ownership, even after the original source is moved.
  const archived = cfg.candidate + '-archived'
  await fs.rename(cfg.candidate, archived)
  await fs.symlink(archived, cfg.candidate)
  const removed = await cli('uninstall')
  assert.equal(removed.status, 'uninstalled')
  assert.equal(removed.release, 'blocked')
  assert.equal(removed.scope, 'program-files-only')
  for (const path of [...ownFiles, original.version, join(cfg.prefix, '.native-maintenance.lock')]) await missing(path)
  assert.deepEqual(await fs.readFile(plan.inventory), inventory)
  assert.deepEqual(JSON.parse(await fs.readFile(receipt)), { schemaVersion: 1, installationId: 'v1',
    inventoryHash: sha256(inventory), status: 'program-files-removed', release: 'blocked', profilePreserved: true })
  for (const [path, bytes] of preserved) assert.equal(await fs.readFile(path, 'utf8'), bytes, path)
  assert.deepEqual(await checkFixture(archived), { status: 'candidate-bytes-checked', manifest })
  await fs.unlink(cfg.candidate)
  await fs.rename(archived, cfg.candidate)
  await assert.rejects(cli('install')) // retired ID remains reserved
  await missing(original.version)
})

test('uninstall checks manifest, inventory inode and receipt before deleting files', linuxOnly, async t => {
  const { cfg, cli, receipt } = await isolatedFixture(t)
  const installed = await cli('install')
  const manifestPath = join(installed.version, manifestName)
  const installedManifest = await fs.readFile(manifestPath, 'utf8')
  await fs.writeFile(manifestPath, installedManifest + '\n') // same semantics, different installed bytes
  await assert.rejects(cli('uninstall'))
  await fs.writeFile(manifestPath, installedManifest)
  const unlisted = join(installed.version, 'user-data.txt')
  await put(unlisted, 'unowned bytes')
  await assert.rejects(cli('uninstall'))
  assert.equal(await fs.readFile(unlisted, 'utf8'), 'unowned bytes')
  await fs.unlink(unlisted)
  await put(receipt, 'unowned receipt')
  await assert.rejects(cli('uninstall'))
  assert.equal(await fs.readFile(receipt, 'utf8'), 'unowned receipt')
  await fs.unlink(receipt)
  const adapter = join(installed.version, migrationEntry)
  await fs.rename(adapter, adapter + '.original')
  await fs.copyFile(adapter + '.original', adapter, constants.COPYFILE_EXCL)
  await fs.unlink(adapter + '.original')
  await assert.rejects(cli('uninstall'))
  assert.equal(await fs.readFile(adapter, 'utf8'), migrationFixture)
  assert.ok((await fs.stat(installed.launcher)).isFile())
  await missing(receipt)
  assert.ok((await fs.stat(join(cfg.prefix, 'inventory-v1.json'))).isFile())
})
