// Candidate-only tools. Import/inspect never execute supplied binaries or install dependencies.
import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { lstat, mkdir, open, readdir, realpath, writeFile } from 'node:fs/promises'
import { dirname, isAbsolute, join, relative, resolve } from 'node:path'
import { builtinModules } from 'node:module'
import { verifyNativeLicenseEvidence } from './native-license.mjs'
import { checkNativeNodePty, validateNodePtyIdentity } from './native-node-pty.mjs'

export const NATIVE_ENTRIES = Object.freeze({
  'agent-sidecar': 'src/host/agent-sidecar.ts',
  'profile-sidecar': 'src/host/profile-sidecar.ts',
  'agent-runtime': 'src/main/agent-runtime.ts',
  'policy-client': 'src/host/policy-client.ts',
  'data-migration': 'src/host/native-data-migration-entry.ts',
  'diagnostic-sidecar': 'src/host/dev-sidecar.mjs'
})
export const RELEASE_BLOCKERS = Object.freeze([
  'G4/G5/G6 UI acceptance', 'target-platform Node ABI/PTY/DLL and GPU verification',
  'dependency licenses, assets/fonts and provenance/signatures',
  'four-layer zero-WebView complete receipt', 'data import/rollback and performance',
  'external authentication/model/cost authorization', 'installation/default-client/release authorization'
])
export const sha256 = bytes => createHash('sha256').update(bytes).digest('hex')
const hash = value => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)
const text = value => typeof value === 'string' && value.trim().length > 0
const actual = value => text(value) && !/^(?:unknown|pending|unavailable|tbd|latest|auto)$/i.test(value.trim())
const fail = message => { throw new Error(message) }
const keys = (value, required, optional = []) => value && typeof value === 'object' && !Array.isArray(value) &&
  required.every(key => Object.hasOwn(value, key)) && Object.keys(value).every(key => [...required, ...optional].includes(key))
export function absolutePath(value) {
  if (!text(value) || !isAbsolute(value) || value.includes('\0')) fail('Explicit host absolute path required')
  return value
}
export function packagePath(value) {
  if (!text(value) || value.includes('\\') || value.includes(':') || value.includes('\0') ||
    value.split('/').some(part => !part || part === '.' || part === '..') || isAbsolute(value)) fail('Invalid candidate relative path')
  return value
}
export function forbiddenComponent(value) {
  return /electron|chromium|(?:^|[\s/_.@-])(?:wry|cef)(?:$|[\s/_.@-])|webkit|webview2|wkwebview|react(?:-dom)?|(?:^|[/@-])xterm(?:$|[/.-])/i.test(value)
}
/** Pure layout mapping for later explicit host injection; never launches or installs a client. */
export function buildNativeArtifactLayout({ root, platform, pty = false }) {
  absolutePath(root)
  if (!['linux', 'darwin', 'win32'].includes(platform)) fail('Explicit target platform required')
  const entries = Object.fromEntries(Object.keys(NATIVE_ENTRIES).map(name => [name, join(root, 'service', `${name}.mjs`)]))
  return { root, gpuiExecutable: join(root, 'bin', platform === 'win32' ? 'pion-native.exe' : 'pion-native'),
    nodeExecutable: platform === 'win32' ? join(root, 'node/node.exe') : join(root, 'node/bin/node'),
    entries, sdkCodeRoot: join(root, 'service/node_modules/@earendil-works/pi-coding-agent'),
    nodePtyRoot: pty ? join(root, 'native-modules/node-pty') : undefined,
    manifest: join(root, 'native-runtime.manifest.json') }
}

function sensitivePath(value) {
  return /(?:^|\/)(?:auth\.json|credentials(?:\.json)?|settings\.json|\.env(?:\..*)?|\.ssh|\.pion|\.pi|home|userData|profile|sessions)(?:\/|$)/i.test(value)
}
const inside = (root, path) => { const rel = relative(root, path); return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel)) }

/** Metadata-only validation; caller facts remain supplied claims, never target-runtime proof. */
export function inspectNativePlan(plan) {
  if (plan?.schemaVersion !== 2 || !['linux', 'darwin', 'win32'].includes(plan.platform) || !['x64', 'arm64'].includes(plan.arch)) fail('Candidate schemaVersion 2/platform/arch required')
  absolutePath(plan.output)
  validateNodePtyIdentity(plan.node)
  if (plan.node.platform !== plan.platform || plan.node.arch !== plan.arch) fail('Node target mismatch')
  if (!keys(plan.sdk, ['version', 'hostPatchVersion']) || plan.sdk.version !== '1.4.0' || plan.sdk.hostPatchVersion !== 1) fail('Pinned SDK/host patch required')
  if (!Array.isArray(plan.files) || !plan.files.length) fail('Explicit file allowlist required')
  const paths = new Set()
  for (const file of plan.files) {
    if (!keys(file, ['source', 'path', 'size', 'sha256', 'executable', 'component', 'version', 'license', 'provenance'], ['node'])) fail('Unknown/missing file metadata')
    absolutePath(file.source)
    packagePath(file.path)
    if (paths.has(file.path.toLowerCase())) fail('Duplicate/case-colliding candidate path')
    paths.add(file.path.toLowerCase())
    if (!Number.isSafeInteger(file.size) || file.size < 0 || !hash(file.sha256) ||
      !actual(file.version) || !actual(file.license) || !actual(file.provenance) || typeof file.executable !== 'boolean' ||
      !['gpui', 'node', 'sdk', 'service', 'native-module', 'license', 'metadata', 'asset'].includes(file.component)) fail('Actual version/hash/license/provenance/file metadata required')
    if (forbiddenComponent(file.path) || sensitivePath(file.path)) fail(`Excluded runtime component/data: ${file.path}`)
    if (inside(dirname(resolve(file.source)), resolve(plan.output))) fail('Output must exclude every source directory')
    const prefix = { gpui: 'bin/', node: 'node/', sdk: 'service/node_modules/', service: 'service/',
      'native-module': 'native-modules/', license: 'licenses/', metadata: 'metadata/', asset: 'assets/' }[file.component]
    if (!file.path.startsWith(prefix)) fail('Component outside controlled layout')
    if (file.path.startsWith('service/node_modules/') && file.component !== 'sdk') fail('Package code must retain SDK component identity')
    if (file.path === 'native-runtime.manifest.json') fail('Reserved manifest path')
    if (/\.node$/i.test(file.path)) validateNodePtyIdentity(file.node, plan.node)
  }
  const required = ['bin/' + (plan.platform === 'win32' ? 'pion-native.exe' : 'pion-native'),
    plan.platform === 'win32' ? 'node/node.exe' : 'node/bin/node',
    ...Object.keys(NATIVE_ENTRIES).map(name => `service/${name}.mjs`),
    'service/node_modules/@earendil-works/pi-coding-agent/package.json',
    'service/node_modules/@earendil-works/pi-coding-agent/dist/modes/rpc/rpc-client.js',
    'service/node_modules/@earendil-works/pi-coding-agent/dist/modes/rpc/rpc-client.d.ts',
    'metadata/node-probe.json', 'metadata/bundle-receipt.json', 'metadata/production-dependencies.json',
    'metadata/rust-dependencies.json', 'metadata/license-evidence.json']
  if (required.some(path => !paths.has(path.toLowerCase()))) fail('Missing explicit candidate entry/receipt/SDK file')
  const nodeFile = plan.files.find(file => file.path === required[1])
  if (nodeFile.component !== 'node' || nodeFile.sha256 !== plan.node.sha256 || nodeFile.version !== plan.node.version || !nodeFile.executable) fail('Supplied Node identity mismatch')
  if (!['unavailable', 'candidate'].includes(plan.pty?.status) ||
    !keys(plan.pty, plan.pty.status === 'candidate' ? ['status', 'root'] : ['status'])) fail('Explicit PTY status required')
  if (plan.pty.status === 'candidate') {
    if (plan.pty.root !== 'native-modules/node-pty') fail('Private P6 artifact root required')
    if (!paths.has(`${plan.pty.root}/manifest.json`)) fail('P6 artifact manifest required')
  }
  return { schemaVersion: 2, mode: 'inspect-plan', status: 'pending', platform: plan.platform, arch: plan.arch,
    files: plan.files.map(({ source, path, size, sha256 }) => ({ source, path, size, sha256 })),
    pty: plan.pty.status, release: 'blocked', blockers: [...RELEASE_BLOCKERS],
    uncovered: ['all candidate bytes (metadata-only)', 'supplied Node probe authenticity', 'dynamic/packed code', 'actual target execution'] }
}

/** No-follow held-FD snapshot; no directory traversal outside explicit parents. */
export async function readCandidateFile(path) {
  absolutePath(path)
  const canonicalParent = await realpath(dirname(path))
  if (canonicalParent !== resolve(dirname(path))) fail('Symlinked candidate parent refused')
  const before = await lstat(path)
  if (!before.isFile()) fail('Regular candidate file required')
  const fd = await open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0))
  try {
    const held = await fd.stat()
    const same = stat => stat.isFile() && ['dev', 'ino', 'size', 'mtimeMs', 'ctimeMs'].every(key => stat[key] === before[key])
    if (!same(held)) fail('Candidate changed before read')
    const bytes = await fd.readFile()
    if (!same(await fd.stat()) || !same(await lstat(path)) || bytes.length !== before.size) fail('Candidate changed during read')
    return bytes
  } finally { await fd.close() }
}

// Keep the published preimage and exact patch in sync with apply-sdk-patches.mjs.
const sdkPatches = [
  ['rpc-client.js', '6cbb7d183db13468af61af733013a97ee6f5547ccd44edb1f85647f8bd6f218c', [
    ['export class RpcClient {\n', 'export class RpcClient {\n    static pionHostVersion = 1;\n'],
    ['const childProcess = spawn("node", [cliPath, ...args], {', 'const childProcess = spawn(this.options.nodeExecutable === undefined ? "node" : this.options.nodeExecutable, [cliPath, ...args], {'],
    ['            stdio: ["pipe", "pipe", "pipe"],\n', '            stdio: this.options.onHostPipe === undefined ? ["pipe", "pipe", "pipe"] : ["pipe", "pipe", "pipe", "pipe"],\n            shell: false,\n'],
    ['        // Set up strict JSONL reader for stdout.\n', '        if (this.options.onHostPipe !== undefined) {\n            const hostPipe = childProcess.stdio[3];\n            if (!hostPipe)\n                throw new Error("Agent host pipe missing");\n            this.options.onHostPipe(hostPipe);\n        }\n        // Set up strict JSONL reader for stdout.\n']
  ]],
  ['rpc-client.d.ts', '85ec53b3f019e0176bdbb8f843a213d8ae8aa0bba937dce40291e1315b762b1b', [
    ['import type { AgentMessage, ThinkingLevel }', 'import type { Duplex } from "node:stream";\nimport type { AgentMessage, ThinkingLevel }'],
    ['    cliPath?: string;\n', '    cliPath?: string;\n    /** Node executable (default: resolves "node" via the inherited PATH) */\n    nodeExecutable?: string;\n    /** Receives the private fourth stdio pipe when explicitly requested. */\n    onHostPipe?: (stream: Duplex) => void;\n'],
    ['export declare class RpcClient {\n', 'export declare class RpcClient {\n    static readonly pionHostVersion = 1;\n']
  ]]
]
export function verifySdkPatch(snapshots) {
  const prefix = 'service/node_modules/@earendil-works/pi-coding-agent/'
  const pkg = JSON.parse(snapshots.get(prefix + 'package.json').toString('utf8'))
  if (pkg.name !== '@earendil-works/pi-coding-agent' || pkg.version !== '1.4.0') fail('Actual SDK identity mismatch')
  for (const [name, expected, edits] of sdkPatches) {
    let source = snapshots.get(prefix + 'dist/modes/rpc/' + name).toString('utf8')
    for (const [before, after] of edits) {
      if (source.split(after).length !== 2) fail('SDK host patch missing/mixed')
      source = source.replace(after, before)
    }
    if (sha256(source) !== expected) fail('SDK patch preimage differs from pinned published bytes')
  }
}

export function verifyNativeBundle(snapshots) {
  const receipt = JSON.parse(snapshots.get('metadata/bundle-receipt.json').toString('utf8'))
  if (receipt.schemaVersion !== 2 || receipt.mode !== 'single-batch-esm-splitting' || !receipt.metafile?.outputs ||
    !receipt.metafile?.inputs || !Array.isArray(receipt.outputs)) fail('Single-batch shared-module bundle receipt required')
  for (const [name, source] of Object.entries(NATIVE_ENTRIES)) {
    const output = receipt.outputs.find(item => item.path === `${name}.mjs`)
    const meta = receipt.metafile.outputs[`service/${name}.mjs`]
    if (!output || meta?.entryPoint !== source) fail('Bundle entry identity mismatch')
  }
  const outputPaths = new Set()
  for (const output of receipt.outputs) {
    packagePath(output.path)
    const bytes = snapshots.get(`service/${output.path}`)
    if (!bytes || sha256(bytes) !== output.sha256 || outputPaths.has(output.path)) fail('Bundle output hash/identity mismatch')
    outputPaths.add(output.path)
  }
  for (const path of snapshots.keys()) {
    if (path.startsWith('service/') && !path.startsWith('service/node_modules/') && !outputPaths.has(path.slice(8))) fail('Service code outside shared batch')
  }
  const migration = receipt.metafile.outputs['service/data-migration.mjs']
  if (!Array.isArray(migration?.exports) || ['createMigrationTool', 'captureInstallationGuard'].some(name => !migration.exports.includes(name))) fail('Migration/maintenance factory exports stripped')
  const policy = receipt.metafile.outputs['service/policy-client.mjs']
  if (!Array.isArray(policy?.exports) || ['recordPermissionIntent', 'takePermissionIntent'].some(name => !policy.exports.includes(name))) fail('policy-client exports stripped')
  for (const [path, meta] of Object.entries(receipt.metafile.outputs)) {
    if (!outputPaths.has(path.replace(/^service\//, ''))) fail('Unlisted build output')
    for (const imported of meta.imports ?? []) {
      if (!imported.external && !receipt.metafile.outputs[imported.path]) fail('Missing shared chunk')
      if (forbiddenComponent(imported.path)) fail('Forbidden bundle dependency')
    }
  }
  // Metafile records one output owner per input across entry bundles and shared chunks.
  const owners = new Map()
  for (const [path, meta] of Object.entries(receipt.metafile.outputs)) {
    for (const [input, usage] of Object.entries(meta.inputs ?? {})) {
      if (usage.bytesInOutput > 0 && owners.has(input)) fail(`Duplicated private module identity: ${input}`)
      if (usage.bytesInOutput > 0) owners.set(input, path)
    }
  }
  return receipt
}

/** Strict currently supported 64-bit binary headers; universal/unknown formats stay unavailable. */
export function verifyBinaryTarget(bytes, { platform, arch }) {
  let actual
  if (platform === 'linux' && bytes.length >= 20 && bytes.subarray(0, 4).equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46])) && bytes[4] === 2 && bytes[5] === 1) {
    actual = { 62: 'x64', 183: 'arm64' }[bytes.readUInt16LE(18)]
  } else if (platform === 'win32' && bytes.length >= 64 && bytes.toString('ascii', 0, 2) === 'MZ') {
    const offset = bytes.readUInt32LE(60)
    if (offset <= bytes.length - 6 && bytes.toString('ascii', offset, offset + 4) === 'PE\0\0') actual = { 0x8664: 'x64', 0xaa64: 'arm64' }[bytes.readUInt16LE(offset + 4)]
  } else if (platform === 'darwin' && bytes.length >= 8 && bytes.readUInt32LE(0) === 0xfeedfacf) {
    actual = { 0x01000007: 'x64', 0x0100000c: 'arm64' }[bytes.readUInt32LE(4)]
  }
  if (actual !== arch) fail('Binary target mismatch or unavailable format (no universal/ABI compatibility inference)')
  return { platform, arch: actual }
}

async function snapshotPlan(plan) {
  inspectNativePlan(plan)
  const snapshots = new Map()
  for (const file of plan.files) {
    const bytes = await readCandidateFile(file.source)
    if (bytes.length !== file.size || sha256(bytes) !== file.sha256) fail(`Candidate sha256/size mismatch: ${file.path}`)
    if (['node', 'gpui'].includes(file.component) || /\.(?:node|dll|dylib|so)$/i.test(file.path) ||
      (file.component === 'native-module' && file.executable)) verifyBinaryTarget(bytes, plan)
    snapshots.set(file.path, bytes)
  }
  const probe = JSON.parse(snapshots.get('metadata/node-probe.json').toString('utf8'))
  validateNodePtyIdentity(probe, plan.node)
  verifySdkPatch(snapshots)
  verifyNativeBundle(snapshots)
  verifyNativeLicenseEvidence(plan, snapshots, { sha256, packagePath })
  const deps = JSON.parse(snapshots.get('metadata/production-dependencies.json').toString('utf8'))
  if (!Array.isArray(deps) || !deps.length || deps.some(item => !text(item.name) || !actual(item.version) || !actual(item.license) || forbiddenComponent(item.name))) fail('Production dependency identity/license inventory required')
  return snapshots
}

// Keep exact failed close attempts rooted; a candidate never supplies a clean receipt for them.
const candidateUnknownClosures = new Set()
async function closeCandidate(handle) {
  const close = Promise.resolve().then(() => handle.close())
  try { await close } catch (cause) {
    candidateUnknownClosures.add({ handle, close, cause })
    throw Object.assign(new Error('Candidate file closure unknown', { cause }), { closeUnknown: true })
  }
}
async function writeCandidate(path, bytes, mode = 0o600) {
  const handle = await open(path, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0), mode)
  try { await handle.writeFile(bytes); await handle.sync() } finally { await closeCandidate(handle) }
}
async function syncCandidateDirectory(path) {
  const handle = await open(path, constants.O_RDONLY | (constants.O_DIRECTORY ?? 0) | (constants.O_NOFOLLOW ?? 0))
  try { await handle.sync() } finally { await closeCandidate(handle) }
}

/** Explicit prepare copies supplied bytes only. Failures leave the new partial directory for inspection. */
export async function prepareNativeCandidate(plan) {
  const snapshots = await snapshotPlan(plan)
  const parent = await realpath(dirname(plan.output))
  if (parent !== resolve(dirname(plan.output))) fail('Real output parent required')
  for (const file of plan.files) {
    if (inside(await realpath(dirname(file.source)), join(parent, plan.output.split(/[\\/]/).at(-1)))) fail('Output overlaps source')
  }
  await mkdir(plan.output, { recursive: false })
  for (const file of plan.files) {
    const target = join(plan.output, file.path)
    await mkdir(dirname(target), { recursive: true })
    await writeCandidate(target, snapshots.get(file.path), file.executable ? 0o755 : 0o644)
  }
  if (plan.pty.status === 'candidate') await checkNativeNodePty({ addonRoot: join(plan.output, plan.pty.root), identity: plan.node })
  const manifest = { schemaVersion: 2, platform: plan.platform, arch: plan.arch, node: plan.node, sdk: plan.sdk,
    pty: plan.pty, entries: Object.fromEntries(Object.keys(NATIVE_ENTRIES).map(name => [name, `service/${name}.mjs`])),
    files: plan.files.map(({ source: _source, ...file }) => file), release: 'blocked', blockers: [...RELEASE_BLOCKERS] }
  await writeCandidate(join(plan.output, 'native-runtime.manifest.json'), JSON.stringify(manifest, null, 2) + '\n')
  const directories = new Set([plan.output])
  for (const file of plan.files) {
    for (let directory = dirname(join(plan.output, file.path)); inside(plan.output, directory); directory = dirname(directory)) {
      directories.add(directory); if (directory === plan.output) break
    }
  }
  for (const directory of [...directories].sort((a, b) => b.length - a.length)) await syncCandidateDirectory(directory)
  await syncCandidateDirectory(dirname(plan.output))
  return { output: plan.output, manifest, status: 'candidate-only', release: 'blocked' }
}

export function validateNativeManifest(manifest) {
  if (!keys(manifest, ['schemaVersion', 'platform', 'arch', 'node', 'sdk', 'pty', 'entries', 'files', 'release', 'blockers']) ||
    manifest.schemaVersion !== 2 || manifest.release !== 'blocked' || !Array.isArray(manifest.files) ||
    !Array.isArray(manifest.blockers) || RELEASE_BLOCKERS.some(blocker => !manifest.blockers.includes(blocker)) ||
    !keys(manifest.entries, Object.keys(NATIVE_ENTRIES)) ||
    Object.keys(NATIVE_ENTRIES).some(name => manifest.entries[name] !== `service/${name}.mjs`)) fail('Invalid schemaVersion 2 candidate manifest')
  // Full semantic fields are checked by inspectNativePlan after sources are injected.
  for (const file of manifest.files) {
    if (!keys(file, ['path', 'size', 'sha256', 'executable', 'component', 'version', 'license', 'provenance'], ['node'])) fail('Invalid manifest file fields')
  }
  return manifest
}

export async function checkNativeCandidate(root) {
  absolutePath(root)
  const manifest = JSON.parse((await readCandidateFile(join(root, 'native-runtime.manifest.json'))).toString('utf8'))
  validateNativeManifest(manifest)
  const listed = new Set(manifest.files.map(file => packagePath(file.path)))
  const actual = []
  const directories = new Set([...listed].flatMap(path => path.split('/').slice(0, -1).map((_, index) => path.split('/').slice(0, index + 1).join('/'))))
  async function walk(directory, prefix = '') {
    for (const item of await readdir(directory, { withFileTypes: true })) {
      const name = prefix + item.name
      if (item.isDirectory() && directories.has(name)) await walk(join(directory, item.name), name + '/')
      else if (!item.isFile() || (name !== 'native-runtime.manifest.json' && !listed.has(name))) fail(`Unlisted file/symlink: ${name}`)
      else {
        const file = manifest.files.find(file => file.path === name)
        if (file?.executable && manifest.platform !== 'win32' && ((await lstat(join(directory, item.name))).mode & 0o111) === 0) fail('Missing executable mode')
        actual.push(name)
      }
    }
  }
  await walk(root)
  if (manifest.files.some(file => !actual.includes(file.path))) fail('Missing candidate file')
  // Reuse full validation with a fictional separate new output; check performs no writes.
  const plan = { ...manifest, output: join(dirname(root), '.native-check-unused'),
    files: manifest.files.map(file => ({ ...file, source: join(root, file.path) })) }
  await snapshotPlan(plan)
  if (manifest.pty.status === 'candidate') await checkNativeNodePty({ addonRoot: join(root, manifest.pty.root), identity: manifest.node })
  return { status: 'candidate-bytes-checked', release: 'blocked', manifest,
    uncovered: ['supplied probe authenticity/actual ABI', 'dynamic/packed modules', 'platform execution', 'full G7 receipt'] }
}

/** One controlled build call for ALL entries; packages remain external in a private service tree.
 * This is source implementation only until an explicitly authorized invocation.
 */
export async function buildNativeService({ sourceRoot, output, node, authorizeBuild = false }) {
  if (authorizeBuild !== true) fail('Explicit --authorize-build required')
  validateNodePtyIdentity(node)
  absolutePath(sourceRoot); absolutePath(output)
  const source = await realpath(sourceRoot)
  const parent = await realpath(dirname(output))
  if (inside(source, join(parent, output.split(/[\\/]/).at(-1)))) fail('Build output must exclude source tree')
  await mkdir(output, { recursive: false })
  const { build } = await import('esbuild')
  const builtins = new Set([...builtinModules, ...builtinModules.map(name => `node:${name}`)])
  const result = await build({ absWorkingDir: source, entryPoints: NATIVE_ENTRIES, outdir: 'service',
    bundle: true, splitting: true, format: 'esm', platform: 'node', packages: 'external',
    target: `node${node.version.slice(1)}`, outExtension: { '.js': '.mjs' }, chunkNames: 'chunks/[name]-[hash]',
    metafile: true, write: false, sourcemap: false, plugins: [{ name: 'native-boundary', setup(api) {
      api.onResolve({ filter: /^(?:electron|react(?:-dom)?|@xterm\/)/ }, args => ({ errors: [{ text: `Excluded native dependency: ${args.path}` }] }))
    } }] })
  const outputs = []
  for (const file of result.outputFiles) {
    const path = relative(join(source, 'service'), file.path).replaceAll('\\', '/')
    packagePath(path)
    await mkdir(dirname(join(output, path)), { recursive: true })
    await writeFile(join(output, path), file.contents, { flag: 'wx' })
    outputs.push({ path, sha256: sha256(file.contents) })
  }
  const externalDependencies = [...new Set(Object.values(result.metafile.outputs).flatMap(meta =>
    meta.imports.filter(item => item.external && !builtins.has(item.path)).map(item => item.path)))]
  const receipt = { schemaVersion: 2, mode: 'single-batch-esm-splitting', outputs,
    metafile: result.metafile, externalDependencies, release: 'blocked',
    uncovered: ['computed imports/SDK dynamic loaders', 'production dependency closure', 'all target execution'] }
  await writeFile(join(output, 'bundle-receipt.json'), JSON.stringify(receipt, null, 2) + '\n', { flag: 'wx' })
  return receipt
}
