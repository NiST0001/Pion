// Explicit side-by-side maintenance. Construction performs no filesystem access.
import * as fs from 'node:fs/promises'
import { constants } from 'node:fs'
import { dirname, join, relative, resolve, isAbsolute } from 'node:path'
import { checkNativeCandidate, prepareNativeCandidate, sha256, packagePath } from './native-package.mjs'
import { nativeLaunchCommand, prepareNativeLaunch } from './native-launch.mjs'

const fail = () => { throw new Error('Native maintenance refused; inspect retained state') }
const inside = (a, b) => { const r = relative(a, b); return r === '' || (r !== '..' && !r.startsWith('../') && !isAbsolute(r)) }
const overlap = (a, b) => inside(a, b) || inside(b, a)
const quote = s => `'${s.replaceAll("'", "'\\''")}'`
const keys = ['candidate', 'prefix', 'legacyRoot', 'userData', 'sdkAgentDir', 'actualHome', 'cwd']
function normalize(o) {
  if (!o || keys.some(k => typeof o[k] !== 'string' || !isAbsolute(o[k]) || resolve(o[k]) !== o[k] || /[\x00-\x1f\x7f]/.test(o[k]))) fail()
  if (typeof o.installationId !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$/.test(o.installationId) || o.installationId === '.' || o.installationId === '..') fail()
  if (!['read-only', 'interactive'].includes(o.mode)) fail()
  if (['candidate', 'legacyRoot', 'userData', 'sdkAgentDir'].some(k => overlap(o.prefix, o[k])) ||
    ['actualHome', 'cwd'].some(k => inside(o.prefix, o[k]))) fail()
  const launch = prepareNativeLaunch(o)
  return { ...Object.fromEntries([...keys, 'installationId', 'mode'].map(k => [k, o[k]])),
    ...(launch.notificationExecutable === undefined ? {} : { notificationExecutable: launch.notificationExecutable }) }
}
const paths = o => ({ version: join(o.prefix, 'versions', o.installationId), launcher: join(o.prefix, 'bin', `pion-native-${o.installationId}`), inventory: join(o.prefix, `inventory-${o.installationId}.json`) })
const removalReceipt = o => join(o.prefix, `uninstalled-${o.installationId}.json`)
function launcher(o, manifest) {
  const cmd = nativeLaunchCommand({ ...o, candidate: paths(o).version }, manifest)
  // env -i limits inheritance to the display/platform allowlist and explicit HOME.
  const names = ['LANG', 'LC_ALL', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR', 'XDG_DATA_DIRS', 'FONTCONFIG_PATH', 'FONTCONFIG_FILE', 'VK_ICD_FILENAMES', 'VK_DRIVER_FILES', 'DRI_PRIME', 'LIBGL_DRIVERS_PATH']
  if (o.notificationExecutable) names.push('DBUS_SESSION_BUS_ADDRESS')
  const setup = names.map(n => `[ "\${${n}+x}" ] && set -- "$@" ${n}="\$${n}"`).join('\n')
  return `#!/bin/sh\nset --\n${setup}\nexec /usr/bin/env -i "$@" ${quote('HOME=' + o.actualHome)} ${[cmd.executable, ...cmd.argv].map(quote).join(' ')}\n`
}

export function createNativeInstaller({ io = fs, checkCandidate = checkNativeCandidate, prepareCandidate = prepareNativeCandidate,
  platform = process.platform, arch = process.arch } = {}) {
  // Retain unknown close operations and their handles for the lifetime of this owner.
  const unknown = []
  const heldLocks = new Set()
  let pending
  let poisoned = false
  async function close(fd) {
    const pending = Promise.resolve().then(() => fd.close())
    try { await pending } catch (cause) {
      poisoned = true; unknown.push({ fd, pending, cause })
      throw Object.assign(new Error('Native maintenance close unknown', { cause }), { closeUnknown: true })
    }
  }
  async function dirsync(path) {
    const fd = await io.open(path, constants.O_RDONLY | (constants.O_DIRECTORY ?? 0) | (constants.O_NOFOLLOW ?? 0))
    try { await fd.sync() } finally { await close(fd) }
  }
  async function canonical(path) {
    try {
      const st = await io.lstat(path)
      if (st.isSymbolicLink() || await io.realpath(path) !== path) fail()
    } catch (e) {
      if (e.code !== 'ENOENT') throw e
      const parent = dirname(path); if (parent === path) throw e
      await canonical(parent)
    }
  }
  async function verifyRoots(o, action) {
    for (const key of keys) if (key !== 'candidate' || action !== 'uninstall') await canonical(o[key])
  }
  async function requireAbsent(path) {
    try { await io.lstat(path) } catch (error) { if (error.code === 'ENOENT') return; throw error }
    fail()
  }
  async function makeDir(path) {
    await canonical(dirname(path))
    try { await io.mkdir(path, { mode: 0o700 }); await dirsync(dirname(path)) } catch (e) {
      if (e.code !== 'EEXIST') throw e
      const s = await io.lstat(path); if (!s.isDirectory() || s.isSymbolicLink()) fail()
      await canonical(path)
    }
  }
  async function writeNew(path, bytes, mode) {
    const fd = await io.open(path, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0), mode)
    try { await fd.writeFile(bytes); await fd.sync() } finally { await close(fd) }
    await dirsync(dirname(path))
  }
  async function snapshot(path) {
    await canonical(dirname(path))
    const before = await io.lstat(path, { bigint: true })
    if (!before.isFile() || before.isSymbolicLink() || before.nlink !== 1n) fail()
    const fd = await io.open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0))
    try {
      const st = await fd.stat({ bigint: true }); const bytes = await fd.readFile(); const after = await fd.stat({ bigint: true }); const now = await io.lstat(path, { bigint: true })
      const same = x => x.dev === before.dev && x.ino === before.ino && x.size === before.size && x.mtimeNs === before.mtimeNs && x.ctimeNs === before.ctimeNs && x.nlink === 1n
      if (!same(st) || !same(after) || !same(now) || BigInt(bytes.length) !== before.size) fail()
      return { dev: String(before.dev), ino: String(before.ino), hash: sha256(bytes), bytes }
    } finally { await close(fd) }
  }
  async function syncTree(version, manifest) {
    const dirs = new Set([version])
    for (const file of [...manifest.files.map(f => f.path), 'native-runtime.manifest.json']) {
      packagePath(file); const p = join(version, file); await canonical(dirname(p))
      const fd = await io.open(p, constants.O_RDWR | (constants.O_NOFOLLOW ?? 0))
      try { await fd.chmod(file === 'native-runtime.manifest.json' ? 0o600 : manifest.files.find(f => f.path === file).executable ? 0o700 : 0o600); await fd.sync() } finally { await close(fd) }
      let d = dirname(p); while (inside(version, d)) { dirs.add(d); if (d === version) break; d = dirname(d) }
    }
    for (const d of [...dirs].sort((a, b) => b.length - a.length)) await dirsync(d)
    await dirsync(dirname(version))
  }
  async function unlinkOwned(path, record, assertOwned) {
    await assertOwned()
    await canonical(dirname(path))
    const fd = await io.open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0))
    let unverifiedUnlink = false
    try {
      const held = await fd.stat({ bigint: true }), named = await io.lstat(path, { bigint: true }), bytes = await fd.readFile()
      if (!held.isFile() || !named.isFile() || named.isSymbolicLink() || held.nlink !== 1n || named.nlink !== 1n
        || String(held.dev) !== record.dev || String(held.ino) !== record.ino || held.dev !== named.dev || held.ino !== named.ino
        || sha256(bytes) !== record.hash) fail()
      await assertOwned()
      const final = await io.lstat(path, { bigint: true }), finalHeld = await fd.stat({ bigint: true })
      if (final.dev !== held.dev || final.ino !== held.ino || final.size !== held.size || final.ctimeNs !== held.ctimeNs
        || finalHeld.dev !== held.dev || finalHeld.ino !== held.ino || finalHeld.size !== held.size || finalHeld.ctimeNs !== held.ctimeNs) fail()
      await io.unlink(path)
      unverifiedUnlink = true
      const after = await fd.stat({ bigint: true })
      if (after.dev !== held.dev || after.ino !== held.ino || after.nlink !== 0n) fail()
      unverifiedUnlink = false
      await dirsync(dirname(path)); await assertOwned()
    } catch (cause) {
      if (!unverifiedUnlink) throw cause
      poisoned = true; unknown.push({ fd, path, record, cause })
      throw Object.assign(new Error('Native unlink identity unknown', { cause }), { closeUnknown: true })
    } finally { if (!unverifiedUnlink) await close(fd) }
  }
  async function checked(root) {
    await canonical(root)
    const c = await checkCandidate(root)
    if (c?.status !== 'candidate-bytes-checked' || c.manifest?.platform !== platform || c.manifest.arch !== arch) fail()
    return c.manifest
  }
  async function verifyRecord(path, record) {
    const current = await snapshot(path)
    if (current.dev !== record.dev || current.ino !== record.ino || current.hash !== record.hash) fail()
  }
  async function inspect(options) {
    const o = normalize(options); const p = paths(o)
    return { action: 'plan', ...p, source: o.candidate, platform, status: platform === 'linux' ? 'planned' : 'unsupported', release: 'blocked' }
  }
  async function install(o, manifest) {
    const p = paths(o)
    await canonical(dirname(p.version)); await canonical(dirname(p.launcher))
    for (const path of [p.version, p.launcher, p.inventory, removalReceipt(o)]) await requireAbsent(path)
    const script = launcher(o, manifest)
    await makeDir(o.prefix); await makeDir(join(o.prefix, 'versions')); await makeDir(join(o.prefix, 'bin'))
    const plan = { ...manifest, output: p.version, files: manifest.files.map(f => ({ ...f, source: join(o.candidate, packagePath(f.path)) })) }
    await prepareCandidate(plan)
    await syncTree(p.version, manifest)
    const installed = await checked(p.version)
    const stable = value => Array.isArray(value) ? value.map(stable) : value && typeof value === 'object'
      ? Object.fromEntries(Object.keys(value).sort().map(key => [key, stable(value[key])])) : value
    if (JSON.stringify(stable(installed)) !== JSON.stringify(stable(manifest))) fail()
    const records = []
    for (const file of [...manifest.files, { path: 'native-runtime.manifest.json' }]) {
      const { dev, ino, hash, bytes } = await snapshot(join(p.version, file.path))
      if (file.sha256 ? hash !== file.sha256 : JSON.stringify(stable(JSON.parse(bytes))) !== JSON.stringify(stable(manifest))) fail()
      records.push({ path: file.path, dev, ino, hash })
    }
    await writeNew(p.launcher, script, 0o700)
    const { dev, ino, hash } = await snapshot(p.launcher)
    const inventory = { schemaVersion: 1, binding: o, version: p.version, files: records, launcher: { dev, ino, hash }, release: 'blocked' }
    await writeNew(p.inventory, JSON.stringify(inventory) + '\n', 0o600)
    return { status: 'installed', version: p.version, launcher: p.launcher, release: 'blocked' }
  }
  async function uninstall(o, assertOwned) {
    const p = paths(o)
    await requireAbsent(removalReceipt(o))
    const invFile = await snapshot(p.inventory); let inv
    try { inv = JSON.parse(invFile.bytes.toString('utf8')) } catch { fail() }
    if (inv?.schemaVersion !== 1 || JSON.stringify(inv.binding) !== JSON.stringify(o) || inv.version !== p.version || !Array.isArray(inv.files)) fail()
    const manifest = await checked(p.version)
    const expected = [...manifest.files.map(f => f.path), 'native-runtime.manifest.json']
    if (inv.files.length !== expected.length || expected.some((path, i) => inv.files[i]?.path !== path) ||
      manifest.files.some((file, i) => file.sha256 !== inv.files[i].hash)) fail()
    if (sha256(Buffer.from(launcher(o, manifest))) !== inv.launcher?.hash) fail()
    const program = [[p.launcher, inv.launcher], ...inv.files.map(r => [join(p.version, packagePath(r.path)), r])]
    const verifyInventory = async () => {
      for (const [path, record] of program) await verifyRecord(path, record)
      await verifyRecord(p.inventory, invFile)
    }
    // The prefix lock serializes cooperating maintenance only; it does not prove process exit.
    await verifyInventory()
    await requireAbsent(removalReceipt(o))
    for (const [path, record] of program) await unlinkOwned(path, record, assertOwned)
    const dirs = new Set([p.version])
    for (const file of expected) { let d = dirname(join(p.version, file)); while (inside(p.version, d)) { dirs.add(d); if (d === p.version) break; d = dirname(d) } }
    for (const d of [...dirs].sort((a, b) => b.length - a.length)) { await assertOwned(); await io.rmdir(d); await dirsync(dirname(d)); await assertOwned() }
    await verifyRecord(p.inventory, invFile)
    await assertOwned()
    // Keep the original installation inventory and append a program-files-only receipt.
    await writeNew(removalReceipt(o), JSON.stringify({
      schemaVersion: 1, installationId: o.installationId, inventoryHash: invFile.hash,
      status: 'program-files-removed', release: 'blocked', profilePreserved: true
    }) + '\n', 0o600)
    await assertOwned()
    return { status: 'uninstalled', release: 'blocked', scope: 'program-files-only' }
  }
  async function maintain(action, options) {
    if (pending || poisoned) fail()
    const o = normalize(options); if (platform !== 'linux') fail()
    const operation = Promise.resolve().then(async () => {
      await verifyRoots(o, action)
      const manifest = action === 'uninstall' ? undefined : await checked(o.candidate)
      if (action === 'uninstall') {
        const prefix = await io.lstat(o.prefix); if (!prefix.isDirectory() || prefix.isSymbolicLink()) fail()
      } else await makeDir(o.prefix)
      const lockPath = join(o.prefix, '.native-maintenance.lock')
      const fd = await io.open(lockPath, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0), 0o600)
      const record = { path: lockPath, fd, proof: undefined }; heldLocks.add(record)
      let result, error, closeAttempted = false
      try {
        const bytes = JSON.stringify({ installationId: o.installationId, action }) + '\n'
        await fd.writeFile(bytes); await fd.sync(); const st = await fd.stat({ bigint: true })
        record.proof = { dev: String(st.dev), ino: String(st.ino), hash: sha256(Buffer.from(bytes)) }
        closeAttempted = true; await close(fd); await dirsync(o.prefix)
        const assertOwned = async () => {
          try { await verifyRecord(lockPath, record.proof) }
          catch (cause) { poisoned = true; throw cause }
        }
        result = await (action === 'uninstall' ? uninstall(o, assertOwned) : install(o, manifest))
      } catch (cause) {
        if (!closeAttempted) { try { closeAttempted = true; await close(fd) } catch (closing) { poisoned = true; unknown.push({ cause, closing }) } }
        if (cause?.closeUnknown === true) poisoned = true; error = cause
      }
      if (!poisoned && record.proof) {
        try { await unlinkOwned(lockPath, record.proof, async () => {}); heldLocks.delete(record) }
        catch (cause) { poisoned = true; error ??= cause }
      }
      if (error) throw error
      if (poisoned) fail()
      return result
    })
    pending = operation
    try { return await operation } finally { pending = undefined }
  }
  return { inspect, install: options => maintain('install', options), upgrade: options => maintain('upgrade', options),
    uninstall: options => maintain('uninstall', options) }
}
