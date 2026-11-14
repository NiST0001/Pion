import test from 'node:test'
import assert from 'node:assert/strict'
import { createNativeInstaller } from '../../scripts/native-install.mjs'
import { main } from '../../scripts/native-install-cli.mjs'
import { constants } from 'node:fs'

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
test('unsupported uninstall stays blocked even with a receipt-like guard', async () => {
  const installer = createNativeInstaller({ platform: 'win32', captureGuard: async () => ({ passed: true }) })
  await assert.rejects(installer.uninstall(options))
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
const candidateOK = async () => ({ status: 'candidate-bytes-checked', manifest: { platform: 'linux', files: [] } })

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
