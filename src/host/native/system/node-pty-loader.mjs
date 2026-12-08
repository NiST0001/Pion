import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { lstat, open, readdir, realpath } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { isAbsolute, join, posix, win32 } from 'node:path'

const identityKeys = ['version', 'modules', 'platform', 'arch', 'sha256']
export const digest = bytes => createHash('sha256').update(bytes).digest('hex')
const hashPattern = /^[a-f0-9]{64}$/
export const maxFile = 64 * 1024 * 1024
export const maxTotal = 256 * 1024 * 1024
const maxManifest = 256 * 1024

function exactKeys(value, keys) {
  return value && typeof value === 'object' && !Array.isArray(value) &&
    Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key))
}

/** Pure metadata validation. ABI values are facts supplied by an explicit Node probe. */
export function validateNodePtyIdentity(identity, expected = identity) {
  for (const value of [identity, expected]) {
    if (!exactKeys(value, identityKeys) || !/^v\d+\.\d+\.\d+$/.test(value.version) ||
        !/^[1-9]\d*$/.test(value.modules) || !['linux', 'darwin', 'win32'].includes(value.platform) ||
        !['x64', 'arm64'].includes(value.arch) || !hashPattern.test(value.sha256)) {
      throw new Error('Explicit Node version/modules ABI/platform/arch/sha256 identity required')
    }
  }
  if (identityKeys.some(key => identity[key] !== expected[key])) throw new Error('Node identity/ABI mismatch')
  return { ...identity }
}

/** Explicit platform semantics, including Windows paths when inspecting metadata elsewhere. */
export function validateNodePtyExecutable(executable, platform) {
  if (!['linux', 'darwin', 'win32'].includes(platform)) throw new Error('Unknown target platform')
  const paths = platform === 'win32' ? win32 : posix
  if (typeof executable !== 'string' || executable.includes('\0') || !paths.isAbsolute(executable)) {
    throw new Error('Node executable must be an explicit target-platform absolute path')
  }
  return executable
}

function relativeFile(value) {
  if (typeof value !== 'string' || value.length > 512 || !value || value.includes('\\') ||
      value.includes('\0') || value.includes(':') || posix.isAbsolute(value) ||
      value.split('/').some(part => !part || part === '.' || part === '..')) throw new Error('Invalid manifest relative path')
  return value
}

export function validateNodePtyManifest(manifest, expected) {
  if (!exactKeys(manifest, ['schemaVersion', 'node', 'packageVersion', 'entry', 'nativeDirectory', 'files']) ||
      manifest.schemaVersion !== 1 || !/^\d+\.\d+\.\d+(?:-[\w.-]+)?$/.test(manifest.packageVersion) ||
      manifest.entry !== 'lib/index.js' || !Array.isArray(manifest.files) ||
      manifest.files.length < 3 || manifest.files.length > 2048) throw new Error('Invalid node-pty manifest')
  validateNodePtyIdentity(manifest.node, expected)
  const nativeDirectory = manifest.nativeDirectory
  if (!['build/Release', `prebuilds/${manifest.node.platform}-${manifest.node.arch}`].includes(nativeDirectory)) {
    throw new Error('Native directory differs from explicit target platform/arch')
  }
  const names = new Set()
  let total = 0
  for (const file of manifest.files) {
    if (!exactKeys(file, ['path', 'size', 'sha256', 'executable']) ||
        !Number.isSafeInteger(file.size) || file.size < 0 || file.size > maxFile ||
        !hashPattern.test(file.sha256) || typeof file.executable !== 'boolean') throw new Error('Invalid file/hash budget')
    const name = relativeFile(file.path)
    // A single native directory excludes build/Debug and alternative ABI fallbacks.
    if (name !== 'package.json' && name !== 'LICENSE' && !/^lib\/[\w.-]+\.js$/.test(name) &&
        !name.startsWith(`${nativeDirectory}/`)) throw new Error('File outside prepared runtime layout')
    if (names.has(name.toLowerCase())) throw new Error('Duplicate/case-colliding runtime path')
    names.add(name.toLowerCase())
    total += file.size
  }
  const required = ['package.json', manifest.entry]
  if (manifest.node.platform === 'win32') required.push(`${nativeDirectory}/conpty.node`, `${nativeDirectory}/conpty_console_list.node`)
  else required.push(`${nativeDirectory}/pty.node`, `${nativeDirectory}/spawn-helper`)
  if (total > maxTotal || required.some(name => !manifest.files.some(file => file.path === name))) throw new Error('Missing runtime file or total byte budget exceeded')
  return manifest
}

export async function regularBytes(path, limit) {
  const before = await lstat(path)
  if (!before.isFile() || before.size > limit) throw new Error('Expected bounded regular file')
  const handle = await open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0))
  try {
    const held = await handle.stat()
    if (!held.isFile() || held.dev !== before.dev || held.ino !== before.ino || held.size !== before.size) throw new Error('File changed before reading')
    const buffer = Buffer.alloc(before.size + 1)
    let length = 0
    while (length < buffer.length) {
      const { bytesRead } = await handle.read(buffer, length, buffer.length - length, null)
      if (bytesRead === 0) break
      length += bytesRead
    }
    const after = await handle.stat()
    const pathAfter = await lstat(path)
    if (length !== before.size || !pathAfter.isFile() || [after, pathAfter].some(stat =>
      stat.dev !== before.dev || stat.ino !== before.ino || stat.size !== before.size || stat.mtimeMs !== before.mtimeMs)) throw new Error('File changed while reading')
    return buffer.subarray(0, length)
  } finally { await handle.close() }
}

async function readManifestBytes(path, expectedSha256) {
  const bytes = await regularBytes(path, maxManifest)
  const manifestSha256 = digest(bytes)
  if (expectedSha256 !== undefined && manifestSha256 !== expectedSha256) throw new Error('Manifest sha256 mismatch')
  return { bytes, manifestSha256 }
}

export async function readNodePtyManifest(path, { identity, manifestSha256 } = {}) {
  const snapshot = await readManifestBytes(path, manifestSha256)
  return { ...snapshot, manifest: validateNodePtyManifest(JSON.parse(snapshot.bytes.toString('utf8')), identity) }
}

export function privateRoot(path) {
  if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0') ||
      path.split(/[\\/]/).some(part => part.toLowerCase() === 'node_modules')) throw new Error('Private addonRoot must be an absolute path outside shared node_modules')
  return path
}

export async function containedFile(root, relative) {
  const path = join(root, ...relativeFile(relative).split('/'))
  let current = root
  for (const part of relative.split('/').slice(0, -1)) {
    current = join(current, part)
    if (!(await lstat(current)).isDirectory()) throw new Error('Runtime parent must be a real directory')
  }
  return path
}

/** Hash-only inspection; never executes Node or requires node-pty. */
export async function checkNativeNodePty(options) {
  validateNodePtyIdentity(options.identity)
  return checkPreparedNodePty(options)
}

async function checkPreparedNodePty({ addonRoot, identity, manifestSha256 }, selected) {
  privateRoot(addonRoot)
  if (!(await lstat(addonRoot)).isDirectory()) throw new Error('Explicit private addonRoot directory required')
  privateRoot(await realpath(addonRoot))
  const path = join(addonRoot, 'manifest.json')
  const snapshot = selected ?? await readNodePtyManifest(path, { identity, manifestSha256 })
  // The runtime selected its ABI from a first read. Re-read the actual file
  // after the ABI check; only reuse the parsed manifest when its bytes match.
  if (selected) await readManifestBytes(path, selected.manifestSha256)
  const manifest = selected ? validateNodePtyManifest(snapshot.manifest, identity) : snapshot.manifest
  const listed = new Set(manifest.files.map(file => file.path))
  const directories = new Set(manifest.files.flatMap(file => {
    const parts = file.path.split('/')
    return parts.slice(0, -1).map((_, index) => parts.slice(0, index + 1).join('/'))
  }))
  async function inspect(directory, prefix = '') {
    for (const entry of await readdir(directory, { withFileTypes: true })) {
      const name = prefix + entry.name
      if (entry.isDirectory() && directories.has(name)) await inspect(join(directory, entry.name), name + '/')
      else if (!entry.isFile() || (name !== 'manifest.json' && !listed.has(name))) throw new Error('Unlisted runtime file or symlink')
    }
  }
  await inspect(addonRoot)
  for (const file of manifest.files) {
    const path = await containedFile(addonRoot, file.path)
    const content = await regularBytes(path, maxFile)
    if (content.length !== file.size || digest(content) !== file.sha256) throw new Error(`Runtime sha256/size mismatch: ${file.path}`)
    if (identity.platform !== 'win32' && file.executable && ((await lstat(path)).mode & 0o111) === 0) throw new Error('Runtime helper missing executable mode')
  }
  const pkg = JSON.parse((await regularBytes(join(addonRoot, 'package.json'), maxManifest)).toString('utf8'))
  if (pkg.name !== 'node-pty' || pkg.version !== manifest.packageVersion || pkg.main !== manifest.entry || pkg.type === 'module') throw new Error('node-pty JS package identity mismatch')
  return { entry: join(addonRoot, ...manifest.entry.split('/')), nativeDirectory: join(addonRoot, ...manifest.nativeDirectory.split('/')), manifestSha256: snapshot.manifestSha256, identity: { ...identity } }
}

async function loadPreparedNodePty({ addonRoot, nodeExecutable, identity, manifestSha256 }, selected) {
  if (process.versions.electron || process.version !== identity.version || process.versions.modules !== identity.modules ||
      process.platform !== identity.platform || process.arch !== identity.arch ||
      await realpath(process.execPath) !== await realpath(nodeExecutable)) throw new Error('Active Node identity/ABI mismatch')
  if (digest(await regularBytes(nodeExecutable, maxTotal)) !== identity.sha256) throw new Error('Active Node executable sha256 mismatch')
  const checked = await checkPreparedNodePty({ addonRoot, identity, manifestSha256 }, selected)
  return createRequire(import.meta.url)(checked.entry)
}

/** Compatibility factory for callers that already have the expected Node identity. */
export function createNativeNodePtyLoader({ addonRoot, nodeExecutable, identity, manifestSha256 }) {
  validateNodePtyIdentity(identity)
  validateNodePtyExecutable(nodeExecutable, identity.platform)
  return () => loadPreparedNodePty({ addonRoot, nodeExecutable, identity, manifestSha256 })
}

/** Construct without IO. The first terminal open retains the actual load attempt,
 * including rejection, with no install, fallback or automatic retry.
 */
export function createNativePtyLoader({ addonRoot, nodeExecutable, manifestSha256 }) {
  let pending
  return () => pending ??= (async () => {
    if (!isAbsolute(addonRoot) || addonRoot.includes('\0')) throw new Error('Explicit private node-pty root required')
    const snapshot = await readManifestBytes(join(addonRoot, 'manifest.json'), manifestSha256)
    const manifest = JSON.parse(snapshot.bytes.toString('utf8'))
    const identity = manifest.node
    validateNodePtyIdentity(identity)
    validateNodePtyExecutable(nodeExecutable, identity.platform)
    return loadPreparedNodePty({ addonRoot, nodeExecutable, identity }, { ...snapshot, manifest })
  })()
}
