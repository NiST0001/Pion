#!/usr/bin/env node
// Importing this module performs no probing, builds, addon loads or filesystem writes.
import { execFile } from 'node:child_process'
import { chmod, mkdir, realpath, writeFile } from 'node:fs/promises'
import { basename, dirname, isAbsolute, join } from 'node:path'
import { promisify } from 'node:util'
import {
  checkNativeNodePty, containedFile, digest, maxFile, maxTotal, privateRoot,
  readNodePtyManifest, regularBytes, validateNodePtyExecutable, validateNodePtyIdentity,
} from '../src/host/native/system/node-pty-loader.mjs'

export { checkNativeNodePty, validateNodePtyExecutable, validateNodePtyIdentity }
export { createNativeNodePtyLoader, validateNodePtyManifest } from '../src/host/native/system/node-pty-loader.mjs'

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
  const { bytes, manifest, manifestSha256 } = await readNodePtyManifest(manifestPath, { identity })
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
  return checkNativeNodePty({ addonRoot, identity, manifestSha256 })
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

/** Explicit CLI adapter; imports remain inert. */
export async function runNativeNodePtyCli(argv) {
  const args = parseArguments(argv)
  if (args.probe) return probeNodePtyNode({ executable: args.node, platform: args.platform, arch: args.arch })
  if (!args.identity || !isAbsolute(args.identity)) throw new Error('--identity requires an absolute metadata JSON path')
  const identity = JSON.parse((await regularBytes(args.identity, 16384)).toString('utf8'))
  return args.prepare
    ? prepareNativeNodePty({ sourceRoot: args['source-root'], addonRoot: args['addon-root'], manifest: args.manifest, identity })
    : checkNativeNodePty({ addonRoot: args['addon-root'], identity })
}
