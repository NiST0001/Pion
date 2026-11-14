#!/usr/bin/env node
// Importing this module performs no probing, builds, addon loads or filesystem writes.
import { createHash } from 'node:crypto'
import { execFile } from 'node:child_process'
import { constants } from 'node:fs'
import { chmod, lstat, mkdir, open, readdir, realpath, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { basename, dirname, isAbsolute, join, posix, win32 } from 'node:path'
import { promisify } from 'node:util'

const identityKeys = ['version', 'modules', 'platform', 'arch', 'sha256']
const digest = bytes => createHash('sha256').update(bytes).digest('hex')
const hashPattern = /^[a-f0-9]{64}$/
const maxFile = 64 * 1024 * 1024
const maxTotal = 256 * 1024 * 1024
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

async function regularBytes(path, limit) {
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

function privateRoot(path) {
  if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0') ||
      path.split(/[\\/]/).some(part => part.toLowerCase() === 'node_modules')) throw new Error('Private addonRoot must be an absolute path outside shared node_modules')
  return path
}

async function containedFile(root, relative) {
  const path = join(root, ...relativeFile(relative).split('/'))
  let current = root
  for (const part of relative.split('/').slice(0, -1)) {
    current = join(current, part)
    if (!(await lstat(current)).isDirectory()) throw new Error('Runtime parent must be a real directory')
  }
  return path
}

/** Read-only except for executing the explicitly selected Node's metadata expression.
 * No native module is loaded. Invoke only with separate execution approval.
 */
export async function probeNodePtyNode({ executable, platform, arch }) {
  validateNodePtyExecutable(executable, platform)
  if (platform !== process.platform || arch !== process.arch) throw new Error('Node probe requires matching host target; cross-target execution refused')
  const before = await regularBytes(executable, maxTotal)
  const env = { ...process.env }
  for (const key of ['NODE_OPTIONS', 'NODE_PATH', 'ELECTRON_RUN_AS_NODE']) delete env[key]
  const { stdout } = await promisify(execFile)(executable, ['-e',
    'if(process.versions.electron)process.exit(2);process.stdout.write(JSON.stringify({version:process.version,modules:process.versions.modules,platform:process.platform,arch:process.arch}))'],
  { env, encoding: 'utf8', maxBuffer: 16384, shell: false })
  if (!before.equals(await regularBytes(executable, maxTotal))) throw new Error('Node executable changed during probe')
  const identity = { ...JSON.parse(stdout), sha256: digest(before) }
  validateNodePtyIdentity(identity)
  if (identity.platform !== platform || identity.arch !== arch) throw new Error('Probed Node target mismatch')
  return identity
}

/** Hash-only inspection; never executes Node or requires node-pty. */
export async function checkNativeNodePty({ addonRoot, identity, manifestSha256 }) {
  validateNodePtyIdentity(identity)
  privateRoot(addonRoot)
  if (!(await lstat(addonRoot)).isDirectory()) throw new Error('Explicit private addonRoot directory required')
  privateRoot(await realpath(addonRoot))
  const bytes = await regularBytes(join(addonRoot, 'manifest.json'), maxManifest)
  if (manifestSha256 !== undefined && (!hashPattern.test(manifestSha256) || digest(bytes) !== manifestSha256)) throw new Error('Manifest sha256 mismatch')
  const manifest = validateNodePtyManifest(JSON.parse(bytes.toString('utf8')), identity)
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
  return { entry: join(addonRoot, ...manifest.entry.split('/')), nativeDirectory: join(addonRoot, ...manifest.nativeDirectory.split('/')), manifestSha256: digest(bytes), identity: { ...identity } }
}

/** Stage ONLY already-prepared bytes. This never builds/installs/rebuilds or edits the source.
 * The manifest is a caller-supplied candidate attestation, not proof of binary ABI compatibility.
 * A separately authorized target-platform require/PTY smoke is still a release gate.
 */
export async function prepareNativeNodePty({ sourceRoot, addonRoot, manifest: manifestPath, identity }) {
  validateNodePtyIdentity(identity)
  for (const path of [sourceRoot, addonRoot, manifestPath]) {
    if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0')) throw new Error('Explicit absolute sourceRoot/addonRoot/manifest required')
  }
  privateRoot(addonRoot)
  const source = await realpath(sourceRoot)
  const parent = privateRoot(await realpath(dirname(addonRoot)))
  const destination = join(parent, basename(addonRoot))
  if (destination === source || destination.startsWith(source + '/') || destination.startsWith(source + '\\')) throw new Error('Private addonRoot must be separate from source')
  const bytes = await regularBytes(manifestPath, maxManifest)
  const manifest = validateNodePtyManifest(JSON.parse(bytes.toString('utf8')), identity)
  // Snapshot and hash everything before creating the exclusive destination.
  const snapshots = []
  for (const file of manifest.files) {
    const content = await regularBytes(await containedFile(source, file.path), maxFile)
    if (content.length !== file.size || digest(content) !== file.sha256) throw new Error(`Candidate sha256/size mismatch: ${file.path}`)
    snapshots.push([file, content])
  }
  await mkdir(addonRoot, { recursive: false })
  for (const [file, content] of snapshots) {
    const target = join(addonRoot, ...file.path.split('/'))
    await mkdir(dirname(target), { recursive: true })
    await writeFile(target, content, { flag: 'wx', mode: file.executable ? 0o755 : 0o644 })
    if (identity.platform !== 'win32' && file.executable) await chmod(target, 0o755)
  }
  await writeFile(join(addonRoot, 'manifest.json'), bytes, { flag: 'wx' })
  return checkNativeNodePty({ addonRoot, identity, manifestSha256: digest(bytes) })
}

/** Runtime factory: call only at explicit terminal activation; construction is inert.
 * Parent injects this async loader into the Node PTY service. Electron keeps its own loader.
 */
export function createNativeNodePtyLoader({ addonRoot, nodeExecutable, identity, manifestSha256 }) {
  validateNodePtyIdentity(identity)
  validateNodePtyExecutable(nodeExecutable, identity.platform)
  return async () => {
    if (process.versions.electron || process.version !== identity.version || process.versions.modules !== identity.modules ||
        process.platform !== identity.platform || process.arch !== identity.arch ||
        await realpath(process.execPath) !== await realpath(nodeExecutable)) throw new Error('Active Node identity/ABI mismatch')
    if (digest(await regularBytes(nodeExecutable, maxTotal)) !== identity.sha256) throw new Error('Active Node executable sha256 mismatch')
    const checked = await checkNativeNodePty({ addonRoot, identity, manifestSha256 })
    return createRequire(import.meta.url)(checked.entry)
  }
}

function parseArguments(args) {
  const result = {}
  const names = new Set(['node', 'platform', 'arch', 'identity', 'source-root', 'addon-root', 'manifest'])
  for (let i = 0; i < args.length; i++) {
    const key = args[i].slice(2)
    if (!args[i].startsWith('--') || Object.hasOwn(result, key)) throw new Error('Invalid/duplicate argument')
    if (['probe', 'prepare', 'check'].includes(key)) result[key] = true
    else {
      if (!names.has(key) || !args[i + 1] || args[i + 1].startsWith('--')) throw new Error('Invalid argument')
      result[key] = args[++i]
    }
  }
  if (['probe', 'prepare', 'check'].filter(key => result[key]).length !== 1) throw new Error('Select --probe (exec metadata only), --prepare (stage existing bytes only), or --check (hash only); builds and require smoke are separate authorized operations')
  const allowed = result.probe ? ['probe', 'node', 'platform', 'arch'] : result.prepare ? ['prepare', 'identity', 'source-root', 'addon-root', 'manifest'] : ['check', 'identity', 'addon-root']
  if (Object.keys(result).some(key => !allowed.includes(key))) throw new Error('Argument belongs to another operation')
  return result
}

/** Explicit CLI adapter; kept inert when the library is bundled into a host entry. */
export async function runNativeNodePtyCli(argv) {
  const args = parseArguments(argv)
  if (args.probe) return probeNodePtyNode({ executable: args.node, platform: args.platform, arch: args.arch })
  if (!args.identity || !isAbsolute(args.identity)) throw new Error('--identity requires an absolute metadata JSON path')
  const identity = JSON.parse((await regularBytes(args.identity, 16384)).toString('utf8'))
  return args.prepare
    ? prepareNativeNodePty({ sourceRoot: args['source-root'], addonRoot: args['addon-root'], manifest: args.manifest, identity })
    : checkNativeNodePty({ addonRoot: args['addon-root'], identity })
}
