// Explicit side-by-side maintenance. Construction performs no filesystem access.
import * as fs from 'node:fs/promises'
import { constants } from 'node:fs'
import { pathToFileURL } from 'node:url'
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
  if (['candidate', 'legacyRoot', 'userData', 'sdkAgentDir'].some(k => overlap(o.prefix, o[k]))) fail()
  prepareNativeLaunch(o)
  return Object.fromEntries([...keys, 'installationId', 'mode'].map(k => [k, o[k]]))
}
const paths = o => ({ version: join(o.prefix, 'versions', o.installationId), launcher: join(o.prefix, 'bin', `pion-native-${o.installationId}`), inventory: join(o.prefix, `inventory-${o.installationId}.json`) })
function launcher(o, manifest) {
  const cmd = nativeLaunchCommand({ ...o, candidate: paths(o).version }, manifest)
  // env -i limits inheritance to the display/platform allowlist and explicit HOME.
  const names = ['LANG', 'LC_ALL', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR', 'XDG_DATA_DIRS', 'FONTCONFIG_PATH', 'FONTCONFIG_FILE', 'VK_ICD_FILENAMES', 'VK_DRIVER_FILES', 'DRI_PRIME', 'LIBGL_DRIVERS_PATH']
  const setup = names.map(n => `[ "\${${n}+x}" ] && set -- "$@" ${n}="\$${n}"`).join('\n')
  return `#!/bin/sh\nset --\n${setup}\nexec /usr/bin/env -i "$@" ${quote('HOME=' + o.actualHome)} ${[cmd.executable, ...cmd.argv].map(quote).join(' ')}\n`
}

export function createNativeInstaller({ io = fs, checkCandidate = checkNativeCandidate, prepareCandidate = prepareNativeCandidate, captureGuard, platform = process.platform } = {}) {
  // Retain unknown close operations and their handles for the lifetime of this owner.
  const unknown = []
  const heldGuards = new Set()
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
  async function verifyRoots(o) { for (const key of keys) await canonical(o[key]) }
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
    const fd = await io.open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0))
    let keep = false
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
      const after = await fd.stat({ bigint: true })
      if (after.dev !== held.dev || after.ino !== held.ino || after.nlink !== 0n) {
        poisoned = true; keep = true; unknown.push({ fd, path, record, after })
        throw Object.assign(new Error('Native unlink identity unknown'), { closeUnknown: true })
      }
      await dirsync(dirname(path)); await assertOwned()
    } finally { if (!keep) await close(fd) }
  }
  async function checked(root) { const c = await checkCandidate(root); if (c?.status !== 'candidate-bytes-checked' || !c.manifest) fail(); return c.manifest }
  async function inspect(options) {
    const o = normalize(options); const p = paths(o)
    return { action: 'plan', ...p, source: o.candidate, platform, status: platform === 'linux' ? 'planned' : 'unsupported', release: 'blocked' }
  }
  async function install(options) {
    const o = normalize(options); if (platform !== 'linux' || poisoned) fail()
    await verifyRoots(o)
    const manifest = await checked(o.candidate); if (manifest.platform !== 'linux') fail()
    const p = paths(o)
    for (const path of [p.version, p.launcher, p.inventory, join(o.prefix, `uninstalled-${o.installationId}.json`)]) {
      let exists = true
      try { await io.lstat(path) } catch (error) { if (error.code !== 'ENOENT') throw error; exists = false }
      if (exists) fail()
    }
    await makeDir(o.prefix); await makeDir(join(o.prefix, 'versions')); await makeDir(join(o.prefix, 'bin'))
    const plan = { ...manifest, output: p.version, files: manifest.files.map(f => ({ ...f, source: join(o.candidate, packagePath(f.path)) })) }
    await prepareCandidate(plan)
    await syncTree(p.version, manifest)
    const installed = await checked(p.version)
    const stable = value => Array.isArray(value) ? value.map(stable) : value && typeof value === 'object'
      ? Object.fromEntries(Object.keys(value).sort().map(key => [key, stable(value[key])])) : value
    if (JSON.stringify(stable(installed)) !== JSON.stringify(stable(manifest))) fail()
    const records = []
    for (const path of [...manifest.files.map(f => f.path), 'native-runtime.manifest.json']) {
      const { dev, ino, hash } = await snapshot(join(p.version, path)); records.push({ path, dev, ino, hash })
    }
    const script = launcher(o, manifest)
    await writeNew(p.launcher, script, 0o700)
    const { dev, ino, hash } = await snapshot(p.launcher)
    const inventory = { schemaVersion: 1, binding: o, version: p.version, files: records, launcher: { dev, ino, hash }, release: 'blocked' }
    await writeNew(p.inventory, JSON.stringify(inventory) + '\n', 0o600)
    return { status: 'installed', version: p.version, launcher: p.launcher, release: 'blocked' }
  }
  async function uninstall(options) {
    const o = normalize(options); if (platform !== 'linux' || poisoned) fail()
    await verifyRoots(o); const p = paths(o)
    const invFile = await snapshot(p.inventory); let inv
    try { inv = JSON.parse(invFile.bytes.toString('utf8')) } catch { fail() }
    if (inv?.schemaVersion !== 1 || JSON.stringify(inv.binding) !== JSON.stringify(o) || inv.version !== p.version || !Array.isArray(inv.files)) fail()
    const manifest = await checked(p.version)
    const expected = [...manifest.files.map(f => f.path), 'native-runtime.manifest.json']
    if (inv.files.length !== expected.length || expected.some((path, i) => inv.files[i]?.path !== path)) fail()
    if (sha256(Buffer.from(launcher(o, manifest))) !== inv.launcher?.hash) fail()
    let guard
    if (captureGuard) guard = await captureGuard(o.userData, p.version)
    else {
      // Import only from the already verified installed candidate, never a supplied receipt.
      const module = await import(pathToFileURL(join(p.version, 'service/data-migration.mjs')).href)
      if (typeof module.captureInstallationGuard !== 'function') fail()
      guard = await module.captureInstallationGuard(o.userData)
    }
    if (guard && typeof guard === 'object') heldGuards.add(guard)
    if (!guard || guard.userData !== o.userData || typeof guard.assertOwned !== 'function' || typeof guard.release !== 'function') {
      poisoned = true; fail()
    }
    let operationError
    try {
      await guard.assertOwned()
      const all = [[p.launcher, inv.launcher], ...inv.files.map(r => [join(p.version, packagePath(r.path)), r]), [p.inventory, invFile]]
      for (const [path, record] of all) {
        const current = await snapshot(path)
        if (current.dev !== record.dev || current.ino !== record.ino || current.hash !== record.hash) fail()
      }
      // checkCandidate rejects extra entries; preflight everything before the first unlink.
      for (const [path, record] of all.slice(0, -1)) {
        await guard.assertOwned()
        const current = await snapshot(path)
        if (current.dev !== record.dev || current.ino !== record.ino || current.hash !== record.hash) fail()
        await unlinkOwned(path, record, () => guard.assertOwned())
      }
      const dirs = new Set([p.version])
      for (const file of expected) { let d = dirname(join(p.version, file)); while (inside(p.version, d)) { dirs.add(d); if (d === p.version) break; d = dirname(d) } }
      for (const d of [...dirs].sort((a, b) => b.length - a.length)) { await guard.assertOwned(); await io.rmdir(d); await dirsync(dirname(d)); await guard.assertOwned() }
      await guard.assertOwned()
      const currentInventory = await snapshot(p.inventory)
      if (currentInventory.dev !== invFile.dev || currentInventory.ino !== invFile.ino || currentInventory.hash !== invFile.hash) fail()
      // Keep the original installation inventory and append a positive removal receipt.
      await writeNew(join(o.prefix, `uninstalled-${o.installationId}.json`), JSON.stringify({
        schemaVersion: 1, installationId: o.installationId, inventoryHash: invFile.hash,
        status: 'program-files-removed', release: 'blocked', profilePreserved: true
      }) + '\n', 0o600)
      await guard.assertOwned()
    } catch (e) { if (e?.closeUnknown === true) poisoned = true; operationError = e }
    if (!poisoned) {
      try { await guard.release(async () => {}); heldGuards.delete(guard) }
      catch (error) { poisoned = true; heldGuards.add(guard); throw error }
    }
    if (operationError) throw new Error('Native maintenance failed; partial state retained')
    if (poisoned) fail()
    return { status: 'uninstalled', release: 'blocked', scope: 'participating profile writer only' }
  }
  async function maintain(action, options) {
    if (pending || poisoned) fail()
    const operation = Promise.resolve().then(async () => {
      const o = normalize(options); if (platform !== 'linux') fail()
      await verifyRoots(o)
      if (action !== 'uninstall') await checked(o.candidate)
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
        result = await (action === 'uninstall' ? uninstall(options) : install(options))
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
