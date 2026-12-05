// Dev-only: one prepared bundle per worktree; live apps use distinct adjacent stages.
import { createHash } from 'node:crypto'
import { closeSync, constants, fstatSync, lstatSync, mkdirSync, mkdtempSync, openSync, readFileSync,
  linkSync, readdirSync, readlinkSync, readSync, realpathSync, renameSync, rmdirSync, rmSync,
  statfsSync, symlinkSync, unlinkSync, writeFileSync } from 'node:fs'
import { constants as osConstants, homedir, tmpdir } from 'node:os'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import { buildNativeNode, nativeDevEntryFiles, nativeDevExtraSource,
  nativeDevOutputName, nativeDevSourceName, nativeNodeOutputs, nativeWorktreeRealpath } from './native-dev-runtime.mjs'

const stat = path => lstatSync(path, { bigint: true, throwIfNoEntry: false })
const id = info => info && `${info.dev}:${info.ino}`
const stamp = info => `${id(info)}:${info.mode}:${info.size}:${info.mtimeNs}:${info.ctimeNs}`
const digest = value => createHash('sha256').update(value).digest('hex')
const euid = () => BigInt(process.geteuid())
const privateDir = info => info?.isDirectory() && info.uid === euid() && (info.mode & 0o777n) === 0o700n
// Linux statfs types for mounts that can synthesize Unix permissions (in particular ntfs-3g/fuseblk).
const syntheticModes = new Set([0x65735546, 0x4d44, 0x2011bab0, 0x5346544e, 0x7366746e])
const cacheFile = '.pion-native-dev-bundle-v1'
const magic = 'pion-native-dev-bundle-v1\n'
const receipt = '.pion-build-outputs.json'
const maxBundleBytes = 32 * 1024 * 1024

// Read an exact regular file snapshot without following the final component or blocking on a FIFO.
function readRegular(path, before, length) {
  if (!before?.isFile()) throw new Error('Expected a regular native Node file')
  const fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
  try {
    if (stamp(fstatSync(fd, { bigint: true })) !== stamp(before)) throw new Error('Native Node file changed while opening')
    let bytes
    if (length === undefined) bytes = readFileSync(fd)
    else {
      // Prefix-only read for ownership checks, without reading an unknown file into memory.
      bytes = Buffer.alloc(length)
      bytes = bytes.subarray(0, readSync(fd, bytes))
    }
    if ((length === undefined && BigInt(bytes.length) !== before.size) || stamp(fstatSync(fd, { bigint: true })) !== stamp(before)) {
      throw new Error('Native Node file changed while reading')
    }
    return bytes
  } finally { closeSync(fd) }
}

// Vite 7's installed compiler pieces (including nested Vite/esbuild and native variants).
// These are metadata-stamped, not loaded on a warm hit. Source/config bytes are hashed.
const toolchain = ['vite', 'esbuild', 'rollup', '@esbuild', '@rollup', 'fdir', 'picomatch', 'postcss',
  'tinyglobby', 'nanoid', 'picocolors', 'source-map-js', 'es-module-lexer']
const sdk = 'node_modules/@earendil-works/pi-coding-agent'
const files = ['package.json', 'package-lock.json', 'tsconfig.json', 'tsconfig.node.json', 'node_modules/.package-lock.json',
  'scripts/dev-native.mjs', 'scripts/native-dev-runtime.mjs', 'scripts/native-dev-cache.mjs', 'scripts/apply-sdk-patches.mjs', nativeDevExtraSource,
  `${sdk}/package.json`, `${sdk}/dist/config.js`, `${sdk}/dist/modes/rpc/rpc-client.js`, `${sdk}/dist/modes/rpc/rpc-client.d.ts`,
  ...['@earendil-works/pi-ai', 'node-pty', 'typebox'].map(name => `node_modules/${name}/package.json`)]

export function nativeDevInputs(root) {
  const hash = createHash('sha256')
  const add = (...parts) => hash.update(JSON.stringify(parts)).update('\n')
  let skipReason
  function linkTarget(path, absolute, info) {
    const target = nativeWorktreeRealpath(root, absolute)
    if (target === absolute) return
    const targetInfo = stat(target)
    if (!targetInfo?.isDirectory() && !targetInfo?.isFile()) throw new Error(`Expected a regular file or directory for linked input: ${path}`)
    skipReason ??= `workspace-local link: ${path}`
    add(path, stamp(info), target, stamp(targetInfo))
    return target
  }
  function file(path, bytes, absolute = join(root, path), gitMetadata = false) {
    const info = stat(absolute)
    if (info && !gitMetadata && linkTarget(path, absolute, info)) return
    if (info && (!info.isFile() || (gitMetadata && realpathSync(absolute) !== absolute))) {
      throw new Error(`Expected a regular file for native Node input: ${path}`)
    }
    const value = info && bytes ? readRegular(absolute, info) : undefined
    add(path, info && stamp(info), value && digest(value))
    return value
  }
  function tree(path, source, absolute = join(root, path), parents = []) {
    const info = stat(absolute)
    if (!info) { add(path, null); return }
    const target = linkTarget(path, absolute, info)
    if (target && source) return // Any actual import still has to pass the source guard.
    const dir = target ?? absolute
    const dirInfo = target ? stat(dir) : info
    if (target && dirInfo?.isFile() && parents.length) return
    if (!dirInfo?.isDirectory() || parents.includes(dir)) throw new Error(`Expected a local, non-cyclic input directory: ${path}`)
    // Source directory stamps catch remove/restore and compiler resolution changes during a build.
    add(path, stamp(dirInfo))
    const ancestors = [...parents, dir]
    for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : 0)) {
      if (entry.name.startsWith('.')) continue // no env files or installed .bin links
      const child = `${path}/${entry.name}`
      const childPath = join(dir, entry.name)
      if (entry.isDirectory() || (!source && entry.isSymbolicLink())) tree(child, source, childPath, ancestors)
      else if (!source || nativeDevSourceName(entry.name) || entry.isSymbolicLink()) file(child, source, childPath)
    }
  }
  const node = realpathSync(process.execPath)
  add(root, id(stat(root)), node, stamp(stat(node)), process.versions, process.platform, process.arch)
  // Linked checkouts have their own HEAD file. No Git command, user config or index write.
  const git = join(root, '.git')
  const info = stat(git)
  if (info?.isDirectory()) file('.git/HEAD', true, join(git, 'HEAD'), true)
  else if (info) {
    const gitdir = /^gitdir: ([^\0\n]+)\n?$/.exec(file('.git', true, git, true)?.toString())?.[1]
    if (!gitdir) throw new Error('Invalid .git worktree marker; check the Git worktree registration')
    file('.git/HEAD', true, join(resolve(root, gitdir), 'HEAD'), true)
  }
  for (const path of files) file(path, true)
  tree('src', true)
  for (const name of toolchain) tree(`node_modules/${name}`, false)
  return { snapshot: hash.digest('hex'), skipReason }
}

function fileNames(names) {
  if (!Array.isArray(names) || !names.every(name => typeof name === 'string' && nativeDevOutputName(name)) ||
      new Set(names).size !== names.length || !nativeDevEntryFiles.every(name => names.includes(name))) {
    throw new Error('Invalid native Node output receipt')
  }
  return names
}

const directoryId = info => `${id(info)}:${info.uid}:${info.mode}`
// Every ancestor must protect its next component from rename: only root and this uid
// may own directories in the chain, and a shared writable directory must be sticky.
function trustedDirectory(path) {
  const parent = dirname(path)
  const prefix = parent === path ? '' : trustedDirectory(parent).identity
  const info = stat(path)
  if (!info?.isDirectory() || (info.uid !== 0n && info.uid !== euid()) ||
      ((info.mode & 0o022n) !== 0n && (info.mode & 0o1000n) === 0n)) {
    throw new Error(`Unsafe native Node staging directory: ${path}`)
  }
  return { path, info, identity: `${prefix}/${directoryId(info)}` }
}

function withDirectory(path, before, use) {
  const fd = openSync(path, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW)
  try {
    const current = fstatSync(fd, { bigint: true })
    if (id(current) !== id(before) || current.uid !== before.uid || current.mode !== before.mode) {
      throw new Error(`Native Node directory changed while opening: ${path}`)
    }
    return use(`/proc/self/fd/${fd}`)
  } finally { closeSync(fd) }
}

function stageParent(base, name, mode) {
  const parent = trustedDirectory(base), path = join(base, name)
  return withDirectory(base, parent.info, held => {
    // Check the mount before mkdir, so mode-emulating mounts don't collect failed stages.
    if (syntheticModes.has(statfsSync(held).type)) throw new Error(`Native Node staging needs POSIX permissions: ${base}`)
    const child = join(held, name)
    try { mkdirSync(child, { mode }) } catch (error) { if (error.code !== 'EEXIST') throw error }
    const info = stat(child), selected = trustedDirectory(path)
    if (!info?.isDirectory() || (mode === 0o700 && !privateDir(info)) ||
        selected.identity !== `${parent.identity}/${directoryId(info)}`) throw new Error(`Unsafe native Node staging directory: ${path}`)
    return selected
  })
}

function stageIdentity(root, path) {
  const stage = trustedDirectory(path)
  if (!privateDir(stage.info) || realpathSync(path) !== path) throw new Error(`Expected a private 0700 directory: ${path}`)
  const link = join(path, 'node_modules'), entry = stat(link)
  if (dirname(path) === join(root, 'out')) {
    if (entry) throw new Error('Unexpected dependency override in local native Node stage')
    return digest(stage.identity)
  }
  // Normal Node ESM resolution walks from main/ to this link, then follows each
  // package to its real URL (including exports, lazy imports and native addons).
  const modules = join(root, 'node_modules'), target = nativeWorktreeRealpath(root, modules), info = stat(target)
  if (!info?.isDirectory() || !entry?.isSymbolicLink() || readlinkSync(link) !== modules || realpathSync(link) !== target) {
    throw new Error('Native Node stage dependency link changed')
  }
  return digest(`${stage.identity}/${id(stat(root))}/${id(entry)}/${id(info)}/${target}`)
}

function checkStage(root, path, identity) {
  try {
    if (stageIdentity(root, path) === identity) return
  } catch (cause) { throw new Error(`Native Node stage ownership changed: ${path}`, { cause }) }
  throw new Error(`Native Node stage ownership changed: ${path}`)
}

// On Linux, Node can report EDQUOT as { code: 'UNKNOWN', errno: -122, syscall: 'write' }.
function stageWriteError(error, path) {
  const reason = error.code === 'EDQUOT' || error.errno === -osConstants.errno.EDQUOT ? 'EDQUOT: user disk quota exceeded'
    : error.code === 'ENOSPC' ? 'ENOSPC: no space left on device' : undefined
  return reason ? new Error(`Native Node stage write failed at ${path} (${reason}). Check space and user quota on this filesystem.`, { cause: error }) : error
}

export async function buildNativeDevStage(root, stage, identity) {
  const checkStageOwner = () => checkStage(root, stage, identity)
  checkStageOwner()
  try {
    const names = await buildNativeNode(root, stage, { checkStageOwner })
    checkStageOwner()
    writeFileSync(join(stage, receipt), JSON.stringify(names), { flag: 'wx', mode: 0o600 })
  } catch (error) { throw stageWriteError(error, stage) }
}

function makeStage(root, parent, fallback) {
  const { path: out } = parent
  return withDirectory(out, parent.info, held => {
    if (syntheticModes.has(statfsSync(held).type)) throw new Error(`Native Node staging needs POSIX permissions: ${out}`)
    const created = mkdtempSync(join(held, '.pion-native-build-'))
    const name = basename(created), path = join(out, name), info = stat(created)
    const link = join(created, 'node_modules'), modules = join(root, 'node_modules')
    let linked
    try {
      if (!privateDir(info) || info.dev !== parent.info.dev || id(info) !== id(stat(path)) ||
          trustedDirectory(out).identity !== parent.identity) throw new Error(`Expected a private 0700 stage: ${path}`)
      if (fallback) {
        symlinkSync(modules, link, 'dir')
        linked = stat(link)
      }
      const identity = stageIdentity(root, path)
      const check = () => checkStage(root, path, identity)
      if (id(info) !== id(stat(path)) || trustedDirectory(out).identity !== parent.identity ||
          (fallback && id(linked) !== id(stat(link)))) throw new Error(`Native Node stage changed during creation: ${path}`)
      return { path, out, fallback, identity, check, remove() {
        withDirectory(out, parent.info, pinned => {
          check()
          const owned = join(pinned, name)
          if (id(stat(owned)) !== id(info)) throw new Error(`Native Node stage ownership changed: ${path}`)
          rmSync(owned, { recursive: true })
        })
      } }
    } catch (error) {
      // Only try to remove the just-created empty inode and our link, through
      // the pinned parent. Never recurse into an unsafe or unconfirmed stage.
      if (info?.isDirectory() && info.uid === euid() && info.dev === parent.info.dev && id(stat(created)) === id(info)) {
        try {
          if (linked?.isSymbolicLink() && id(linked) === id(stat(link)) && readlinkSync(link) === modules) unlinkSync(link)
          rmdirSync(created)
        } catch { /* Preserve anything unconfirmed. */ }
      }
      throw error
    }
  })
}

export function ownNativeDevStage(worktree) {
  const root = realpathSync(worktree)
  const failures = []
  try { return makeStage(root, stageParent(root, 'out', 0o755), false) } catch (error) { failures.push(error.message) }

  const modules = nativeWorktreeRealpath(root, join(root, 'node_modules'))
  if (!stat(modules)?.isDirectory()) throw new Error(`Expected this worktree's node_modules directory: ${modules}`)
  const name = `.pion-native-dev-${euid()}-${digest(root)}`
  // statfs free space is filesystem-wide: a shared /tmp may have almost no per-user quota.
  // Keep a caller's non-default temp location first; otherwise use the user's cache before /tmp.
  const temp = tmpdir()
  const cacheBases = [process.env.XDG_CACHE_HOME, join(homedir(), '.cache')].filter(base => base && base !== '/tmp' && isAbsolute(base))
  for (const base of new Set([...(temp === '/tmp' ? [] : [temp]), ...cacheBases, '/tmp'])) {
    try {
      if (!isAbsolute(base) || resolve(base) !== base) throw new Error(`Expected an absolute canonical staging base: ${base}`)
      if (cacheBases.includes(base) && !stat(base)) {
        stageParent(dirname(base), basename(base), 0o700) // create only the cache leaf under a trusted parent
      }
      return makeStage(root, stageParent(base, name, 0o700), true)
    } catch (error) { failures.push(stageWriteError(error, base).message) }
  }
  throw new Error(`No safe private native Node stage/cache location. Set TMPDIR to an existing private POSIX directory. ${failures.join('; ')}`)
}

const ownedFile = info => info?.isFile() && info.uid === euid() && (info.mode & 0o777n) === 0o400n && info.nlink === 1n
function withCacheFile(stage, use) {
  stage.check()
  const dir = stageParent(stage.out, '.pion-native-dev-cache', 0o700)
  // Keep the private directory pinned: renaming an ancestor cannot redirect cache IO.
  return withDirectory(dir.path, dir.info, held => {
    stage.check()
    if (realpathSync(dir.path) !== dir.path || trustedDirectory(dir.path).identity !== dir.identity) return false
    return use(join(held, cacheFile))
  })
}

export function restoreNativeDevCache(stage, key) {
  let outputs
  try {
    outputs = withCacheFile(stage, path => {
      const info = stat(path)
      if (!ownedFile(info) || info.size > BigInt(maxBundleBytes)) return
      const text = readRegular(path, info).toString('utf8')
      const data = text.slice(magic.length + 65)
      if (!text.startsWith(magic) || text.slice(magic.length, magic.length + 65) !== `${digest(data)}\n`) return
      const bundle = JSON.parse(data)
      if (bundle.key !== key || !Array.isArray(bundle.outputs) || bundle.outputs.some(row =>
        !Array.isArray(row) || row.length !== 2 || typeof row[1] !== 'string')) return
      fileNames(bundle.outputs.map(row => row[0]))
      return bundle.outputs
    })
  } catch { return false }
  if (!outputs) return false
  stage.check()
  const main = join(stage.path, 'main')
  let path = main
  try {
    mkdirSync(main, { mode: 0o700 })
    for (const [name, code] of outputs) {
      path = join(main, name)
      writeFileSync(path, code, { flag: 'wx', mode: 0o400 })
    }
  } catch (error) { throw stageWriteError(error, path) }
  return true
}

export function preparedNativeDevOutputs(stage, key, cacheHit) {
  stage.check()
  const outputs = nativeNodeOutputs(stage.path)
  if (cacheHit) return { outputs }
  const manifest = join(stage.path, receipt)
  const names = fileNames(JSON.parse(readRegular(manifest, stat(manifest))))
  const main = join(stage.path, 'main')
  if (readdirSync(main).length !== names.length) throw new Error('Unexpected native Node stage contents')
  const chunks = names.map(name => {
    const path = join(main, name)
    return [name, readRegular(path, stat(path)).toString('utf8')]
  })
  if (!key) return { outputs }
  return { outputs, publish() {
    // Readers get one complete immutable record via their open FD, even across concurrent renames.
    // A process never runs directly out of this slot or removes another launch's directory.
    return withCacheFile(stage, path => {
      const prior = stat(path)
      if (prior && (!ownedFile(prior) || !readRegular(path, prior, magic.length).equals(Buffer.from(magic)))) return false
      const data = JSON.stringify({ key, outputs: chunks })
      const archive = `${magic}${digest(data)}\n${data}`
      if (Buffer.byteLength(archive) > maxBundleBytes) return false
      const temp = join(stage.path, 'cache-publication')
      writeFileSync(temp, archive, { flag: 'wx', mode: 0o400 })
      stage.check()
      if (prior) {
        const current = stat(path)
        if (!ownedFile(current) || stamp(current) !== stamp(prior)) return false
        renameSync(temp, path)
      } else {
        linkSync(temp, path) // A competing first publisher or unknown target wins without removal.
        unlinkSync(temp)
      }
      return true
    })
  } }
}
