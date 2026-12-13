// Candidate-only tools. Import/inspect never execute supplied binaries or install dependencies.
import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { lstat, mkdir, open, readdir, readFile, realpath, writeFile } from 'node:fs/promises'
import { dirname, isAbsolute, join, relative, resolve } from 'node:path'
import { isBuiltin } from 'node:module'
import { pathToFileURL } from 'node:url'
import { NATIVE_ENTRIES, NATIVE_ENTRY_EXPORTS, NATIVE_NODE_ONLY_ENTRIES, nativeLocalDependency, nativeNodeSupportsSdk,
  nativeRuntimePackage, retiredUiSource } from './native-dev-runtime.mjs'
import { checkSdkPatch, isSupportedSdkVersion } from './apply-sdk-patches.mjs'
import { checkSdkCatalog } from '../src/host/native/business/sdk-catalog-pins.mjs'
import { verifyNativeLicenseEvidence } from './native-license.mjs'
import { checkNativeNodePty, validateNodePtyIdentity } from './native-node-pty.mjs'

export { NATIVE_ENTRIES }
const servicePath = name => `service/${name}.mjs`
const SDK_ROOT = 'service/node_modules/@earendil-works/pi-coding-agent'
const AI_ROOT = 'service/node_modules/@earendil-works/pi-ai'
const TYPEBOX_ROOT = 'service/node_modules/typebox'
// Pinned package entry points, Pi cold catalog sources, and files read at runtime.
// This is the known minimum, not a transitive/dynamic loader inventory.
export const REQUIRED_SDK_FILES = Object.freeze([
  ...['package.json', 'CHANGELOG.md', 'dist/index.js', 'dist/config.js', 'dist/cli.js', 'dist/bundle/cli.js',
    'dist/bundle/rpc-entry.js', 'dist/modes/rpc/rpc-client.js', 'dist/modes/rpc/rpc-client.d.ts',
    'dist/extensions/mcp/config.js', 'dist/utils/image-resize-worker.js', 'dist/bundle/chunks/image-resize-worker.js',
    'dist/bundle/chunks/codemode-worker.js',
    'dist/core/model-config.js', 'dist/core/provider-composer.js', 'dist/utils/json.js', 'dist/utils/text.js',
    ...['template.html', 'template.css', 'template.js', 'vendor/marked.min.js',
      'vendor/marked-cjk-friendly.min.js', 'vendor/highlight.min.js'].map(name => `dist/core/export-html/${name}`)
  ].map(name => `${SDK_ROOT}/${name}`),
  ...['package.json', 'dist/index.js', 'dist/providers/all.js', 'dist/providers/compat-schema.js',
    'dist/providers/model-schema.js'].map(name => `${AI_ROOT}/${name}`),
  ...['package.json', 'build/index.mjs', 'build/compile/index.mjs'].map(name => `${TYPEBOX_ROOT}/${name}`)
])
export function requiredSdkFiles(version) {
  if (!isSupportedSdkVersion(version)) fail('Pinned SDK version required')
  if (version === '1.4.0') return REQUIRED_SDK_FILES
  const files = [...REQUIRED_SDK_FILES, `${SDK_ROOT}/dist/core/pi-ai-schemas.js`]
  if (version === '1.10.0') {
    for (const entry of ['core/session-export', 'core/bug-report', 'core/bug-report-upload', 'extensions/llama/client']) {
      files.push(`${SDK_ROOT}/dist/${entry}.js`)
    }
  }
  return files
}
const MANIFEST = 'native-runtime.manifest.json'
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
    value.split('/').some(part => !part || /[. ]$|[\x00-\x1f\x7f<>"|?*]/.test(part) ||
      /^(?:con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)/i.test(part)) || isAbsolute(value)) fail('Invalid candidate relative path')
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
  return /(?:^|\/)(?:auth\.json|credentials(?:\.json)?|settings\.json|\.env(?:\..*)?|\.npmrc|\.ssh|\.pion(?:-native-dev)?|\.pi|userData|profiles?|sdk-agent|sessions|ui-preferences\.local\.json|pion-[^/]+\.json|\.pion-native-build-[^/]*)(?:\/|$)/i.test(value)
}
const excludedHostPath = path => {
  const normalized = resolve(path).replaceAll('\\', '/')
  return sensitivePath(normalized) || /(?:^|\/)out(?:\/|$)|\.(?:tmp|orig|bak|swp)$/i.test(normalized)
}
const inside = (root, path) => {
  const rel = relative(root, path)
  return rel === '' || (rel !== '..' && !/^\.\.[\\/]/.test(rel) && !isAbsolute(rel))
}

/** Metadata-only validation; caller facts remain supplied claims, never target-runtime proof. */
export function inspectNativePlan(plan) {
  if (plan?.schemaVersion !== 2 || !['linux', 'darwin', 'win32'].includes(plan.platform) || !['x64', 'arm64'].includes(plan.arch)) fail('Candidate schemaVersion 2/platform/arch required')
  absolutePath(plan.output)
  if (plan.output !== resolve(plan.output)) fail('Normalized candidate output required')
  if (excludedHostPath(plan.output)) fail('Output overlaps excluded staging/profile path')
  validateNodePtyIdentity(plan.node)
  if (!nativeNodeSupportsSdk(plan.node.version)) fail('Candidate requires Node >= 22.19 for the Pi SDK')
  if (plan.node.platform !== plan.platform || plan.node.arch !== plan.arch) fail('Node target mismatch')
  checkSdkManifest(plan.sdk)
  const sdkFiles = requiredSdkFiles(plan.sdk.version)
  if (!Array.isArray(plan.files) || !plan.files.length) fail('Explicit file allowlist required')
  const foldedPaths = new Map()
  const paths = new Map()
  for (const file of plan.files) {
    if (!keys(file, ['source', 'path', 'size', 'sha256', 'executable', 'component', 'version', 'license', 'provenance'], ['node'])) fail('Unknown/missing file metadata')
    absolutePath(file.source)
    packagePath(file.path)
    if (paths.has(file.path)) fail('Duplicate/case-colliding candidate path')
    paths.set(file.path, file)
    const parts = file.path.split('/')
    for (let i = 1; i <= parts.length; i++) {
      const path = parts.slice(0, i).join('/')
      const folded = path.toLowerCase()
      const kind = i === parts.length ? 'file' : 'directory'
      const prior = foldedPaths.get(folded)
      if (prior && (prior.path !== path || prior.kind !== kind)) fail('Case-colliding candidate path/directory')
      foldedPaths.set(folded, { path, kind })
    }
    if (!Number.isSafeInteger(file.size) || file.size < 0 || !hash(file.sha256) ||
      !actual(file.version) || !actual(file.license) || !actual(file.provenance) || typeof file.executable !== 'boolean' ||
      !['gpui', 'node', 'sdk', 'service', 'native-module', 'license', 'metadata', 'asset'].includes(file.component)) fail('Actual version/hash/license/provenance/file metadata required')
    if (forbiddenComponent(file.path) || sensitivePath(file.path) || excludedHostPath(file.source) ||
      /(?:^|\/)(?:out|tmp|temp|home)(?:\/|$)|\.(?:tmp|orig|bak|swp)$/i.test(file.path)) fail(`Excluded runtime component/data: ${file.path}`)
    if (inside(dirname(resolve(file.source)), resolve(plan.output))) fail('Output must exclude every source directory')
    const prefix = { gpui: 'bin/', node: 'node/', sdk: 'service/node_modules/', service: 'service/',
      'native-module': 'native-modules/', license: 'licenses/', metadata: 'metadata/', asset: 'assets/' }[file.component]
    if (!file.path.startsWith(prefix)) fail('Component outside controlled layout')
    if (file.path.startsWith('service/node_modules/') && file.component !== 'sdk') fail('Package code must retain SDK component identity')
    if (/\.node$/i.test(file.path)) validateNodePtyIdentity(file.node, plan.node)
  }
  const required = ['bin/' + (plan.platform === 'win32' ? 'pion-native.exe' : 'pion-native'),
    plan.platform === 'win32' ? 'node/node.exe' : 'node/bin/node',
    ...Object.keys(NATIVE_ENTRIES).map(servicePath),
    ...sdkFiles,
    'metadata/node-probe.json', 'metadata/bundle-receipt.json', 'metadata/production-dependencies.json',
    'metadata/rust-dependencies.json', 'metadata/license-evidence.json']
  for (const path of required) {
    if (!paths.get(path)?.size) fail(`Missing explicit candidate entry/receipt/SDK file: ${path}`)
  }
  if (paths.get(required[0]).component !== 'gpui' || !paths.get(required[0]).executable ||
    Object.keys(NATIVE_ENTRIES).some(name => paths.get(servicePath(name)).component !== 'service') ||
    sdkFiles.some(path => paths.get(path).component !== 'sdk')) fail('Required runtime component identity mismatch')
  const nodeFile = paths.get(required[1])
  if (nodeFile.component !== 'node' || nodeFile.sha256 !== plan.node.sha256 || nodeFile.version !== plan.node.version || !nodeFile.executable) fail('Supplied Node identity mismatch')
  if (!['unavailable', 'candidate'].includes(plan.pty?.status) ||
    !keys(plan.pty, plan.pty.status === 'candidate' ? ['status', 'root'] : ['status'])) fail('Explicit PTY status required')
  if (plan.pty.status === 'candidate') {
    if (plan.pty.root !== 'native-modules/node-pty') fail('Private P6 artifact root required')
    if (!paths.has(`${plan.pty.root}/manifest.json`)) fail('P6 artifact manifest required')
  } else if (plan.files.some(file => file.path.toLowerCase().startsWith('native-modules/node-pty/'))) fail('Unexpected PTY artifact')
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
  } finally { await closeCandidate(fd) }
}

function checkSdkManifest(sdk) {
  if (!keys(sdk, ['version', 'hostPatchVersion']) || !isSupportedSdkVersion(sdk.version) || sdk.hostPatchVersion !== 1) fail('Pinned SDK/host patch required')
}

export async function verifySdkPatch(snapshots, sdk) {
  checkSdkManifest(sdk)
  // Shared verifiers read only bytes already bound to the candidate plan.
  const readBytes = path => {
    const key = path.replaceAll('\\', '/')
    const bytes = snapshots.get(key)
    if (!bytes) fail(`Missing explicit candidate SDK file: ${key}`)
    return bytes
  }
  await checkSdkPatch(SDK_ROOT, sdk.version, readBytes)
  await checkSdkCatalog({ codingRoot: SDK_ROOT, aiRoot: AI_ROOT }, sdk.version, readBytes)
  const typebox = JSON.parse(readBytes(`${TYPEBOX_ROOT}/package.json`).toString('utf8'))
  if (typebox?.name !== 'typebox' || typebox.version !== (sdk.version === '1.10.0' ? '1.3.27' : '1.3.7')) fail('Actual SDK/dependency identity mismatch')
}

export function verifyNativeBundle(snapshots) {
  const bytes = snapshots.get('metadata/bundle-receipt.json')
  if (!bytes) fail('Bundle receipt required')
  const receipt = JSON.parse(bytes.toString('utf8'))
  if (receipt?.schemaVersion !== 2 || receipt.mode !== 'single-batch-esm-splitting' || !receipt.metafile?.outputs ||
    !receipt.metafile?.inputs || !Array.isArray(receipt.outputs) || !Array.isArray(receipt.externalDependencies)) fail('Single-batch shared-module bundle receipt required')
  for (const [name, source] of Object.entries(NATIVE_ENTRIES)) {
    const output = receipt.outputs.find(item => item.path === `${name}.mjs`)
    const meta = receipt.metafile.outputs[servicePath(name)]
    if (!output || meta?.entryPoint !== source) fail('Bundle entry identity mismatch')
    const required = NATIVE_ENTRY_EXPORTS[name]
    if (required && (!Array.isArray(meta.exports) || required.some(exported => !meta.exports.includes(exported)))) fail(`${name} exports stripped`)
  }
  const outputPaths = new Set()
  for (const output of receipt.outputs) {
    packagePath(output.path)
    if (!Object.keys(NATIVE_ENTRIES).some(name => output.path === `${name}.mjs`) &&
      !/^chunk-[A-Z0-9]+\.mjs$/.test(output.path)) fail('Unexpected bundle output path; chunks must be alongside entries')
    const bytes = snapshots.get(`service/${output.path}`)
    if (!bytes || sha256(bytes) !== output.sha256 || outputPaths.has(output.path)) fail('Bundle output hash/identity mismatch')
    outputPaths.add(output.path)
  }
  for (const path of snapshots.keys()) {
    if (path.startsWith('service/') && !path.startsWith('service/node_modules/') && !outputPaths.has(path.slice(8))) fail('Service code outside shared batch')
  }
  const metas = new Map(Object.entries(receipt.metafile.outputs))
  if (metas.size !== outputPaths.size) fail('Bundle receipt output set mismatch')
  const externals = new Set()
  for (const [path, meta] of metas) {
    if (!path.startsWith('service/') || !outputPaths.has(path.slice(8))) fail('Unlisted build output')
    if (!Array.isArray(meta.imports)) fail('Bundle import inventory required')
    for (const imported of meta.imports) {
      if (!text(imported?.path) || forbiddenComponent(imported.path) || retiredUiSource(imported.path)) fail('Forbidden bundle dependency')
      if (!imported.external && !metas.has(imported.path)) fail('Missing shared chunk')
      if (imported.external && !isBuiltin(imported.path)) {
        if (!nativeRuntimePackage(imported.path)) fail(`Unexpected external bundle dependency: ${imported.path}`)
        externals.add(imported.path)
      }
    }
  }
  if (new Set(receipt.externalDependencies).size !== receipt.externalDependencies.length ||
      externals.size !== receipt.externalDependencies.length || !receipt.externalDependencies.every(id => externals.has(id))) fail('External bundle dependency inventory mismatch')
  for (const entry of NATIVE_NODE_ONLY_ENTRIES) {
    const reachable = new Set([servicePath(entry)])
    for (const path of reachable) {
      for (const dependency of metas.get(path).imports) {
        if (!dependency.external) reachable.add(dependency.path)
        else if (!isBuiltin(dependency.path)) fail(`${entry} must remain independent of ${dependency.path}`)
      }
    }
  }
  // Metafile records one output owner per input across entry bundles and shared chunks.
  const owners = new Map()
  for (const [path, meta] of Object.entries(receipt.metafile.outputs)) {
    for (const [input, usage] of Object.entries(meta.inputs ?? {})) {
      if (retiredUiSource(input) || /(?:^|[\\/])node_modules[\\/]/.test(input)) fail(`Unexpected bundled native Node module: ${input}`)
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
  await verifySdkPatch(snapshots, plan.sdk)
  const bundle = verifyNativeBundle(snapshots)
  verifyNativeLicenseEvidence(plan, snapshots, { sha256, packagePath })
  const deps = JSON.parse(snapshots.get('metadata/production-dependencies.json').toString('utf8'))
  const rust = JSON.parse(snapshots.get('metadata/rust-dependencies.json').toString('utf8'))
  if (!deps.length || [...deps, ...rust].some(item => !actual(item.version) || !actual(item.license) || forbiddenComponent(item.name))) fail('Production dependency identity/license inventory required')
  // A reported SDK external must be staged as a local, licensed package. PTY is
  // optional and the explicit private addon root, when supplied, is checked separately.
  for (const id of bundle.externalDependencies) {
    const name = nativeRuntimePackage(id)
    if (name !== 'node-pty' && !snapshots.has(`service/node_modules/${name}/package.json`)) fail(`Missing external bundle package: ${name}`)
  }
  return snapshots
}

async function closeCandidate(handle) {
  await handle.close()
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
  const manifestBytes = JSON.stringify(manifest, null, 2) + '\n'
  await writeCandidate(join(plan.output, MANIFEST), manifestBytes)
  const directories = new Set([plan.output])
  for (const file of plan.files) {
    for (let directory = dirname(join(plan.output, file.path)); inside(plan.output, directory); directory = dirname(directory)) {
      directories.add(directory); if (directory === plan.output) break
    }
  }
  for (const directory of [...directories].sort((a, b) => b.length - a.length)) await syncCandidateDirectory(directory)
  await syncCandidateDirectory(dirname(plan.output))
  return { output: plan.output, manifest, manifestSha256: sha256(manifestBytes), status: 'candidate-only', release: 'blocked' }
}

export function validateNativeManifest(manifest, { runtimeOnly = false } = {}) {
  if ((!runtimeOnly && !keys(manifest, ['schemaVersion', 'platform', 'arch', 'node', 'sdk', 'pty', 'entries', 'files', 'release', 'blockers'])) ||
    manifest?.schemaVersion !== 2 || !Array.isArray(manifest.files) ||
    (!runtimeOnly && (manifest.release !== 'blocked' || !Array.isArray(manifest.blockers) ||
      RELEASE_BLOCKERS.some(blocker => !manifest.blockers.includes(blocker)))) ||
    !keys(manifest.entries, Object.keys(NATIVE_ENTRIES)) ||
    Object.keys(NATIVE_ENTRIES).some(name => manifest.entries[name] !== `service/${name}.mjs`)) fail('Invalid schemaVersion 2 candidate manifest')
  if (runtimeOnly) return manifest
  checkSdkManifest(manifest.sdk)
  // Full file/target semantics are checked by inspectNativePlan after sources are injected.
  for (const file of manifest.files) {
    if (!keys(file, ['path', 'size', 'sha256', 'executable', 'component', 'version', 'license', 'provenance'], ['node'])) fail('Invalid manifest file fields')
  }
  return manifest
}

export async function checkNativeCandidate(root, { expectedManifestSha256, runtimeOnly = false } = {}) {
  absolutePath(root)
  if (!runtimeOnly && (root !== resolve(root) || await realpath(root) !== root)) fail('Canonical candidate root required')
  const manifestPath = join(root, MANIFEST)
  const bytes = runtimeOnly ? await readFile(manifestPath) : await readCandidateFile(manifestPath)
  const manifestSha256 = sha256(bytes)
  if (expectedManifestSha256 !== undefined && (!hash(expectedManifestSha256) || manifestSha256 !== expectedManifestSha256)) fail('Candidate manifest digest mismatch')
  const manifest = validateNativeManifest(JSON.parse(bytes.toString('utf8')), { runtimeOnly })
  if (runtimeOnly) {
    const layout = buildNativeArtifactLayout({ root, platform: manifest.platform })
    for (const file of [layout.gpuiExecutable, layout.nodeExecutable, ...Object.values(layout.entries),
      join(layout.sdkCodeRoot, 'dist/config.js'), join(layout.sdkCodeRoot, 'dist/modes/rpc/rpc-client.js')]) {
      if (!(await lstat(file)).isFile()) fail(`Missing runtime file: ${file}`)
    }
    return { status: 'candidate-runtime-ready', release: 'blocked', root, manifestSha256, manifest,
      uncovered: ['candidate bytes and release evidence', 'actual target execution'] }
  }
  // Check performs no writes; reconstruct the source allowlist from this exact root.
  const plan = { ...manifest, output: join(dirname(root), '.native-check-unused'),
    files: manifest.files.map(file => ({ ...file, source: join(root, packagePath(file.path)) })) }
  inspectNativePlan(plan)
  const listed = new Map(manifest.files.map(file => [file.path, file]))
  const actual = new Set()
  const directories = new Set([...listed.keys()].flatMap(path => path.split('/').slice(0, -1).map((_, index) => path.split('/').slice(0, index + 1).join('/'))))
  async function walk(directory, prefix = '') {
    for (const item of await readdir(directory, { withFileTypes: true })) {
      const name = prefix + item.name
      if (item.isDirectory() && directories.has(name)) await walk(join(directory, item.name), name + '/')
      else if (!item.isFile() || (name !== MANIFEST && !listed.has(name))) fail(`Unlisted file/symlink: ${name}`)
      else {
        const file = listed.get(name)
        if (manifest.platform !== 'win32' && Boolean((await lstat(join(directory, item.name))).mode & 0o111) !== (file?.executable ?? false)) fail(`Candidate executable mode mismatch: ${name}`)
        actual.add(name)
      }
    }
  }
  await walk(root)
  if (!actual.has(MANIFEST) || manifest.files.some(file => !actual.has(file.path))) fail('Missing candidate file')
  await snapshotPlan(plan)
  if (manifest.pty.status === 'candidate') await checkNativeNodePty({ addonRoot: join(root, manifest.pty.root), identity: manifest.node })
  actual.clear()
  await walk(root)
  if (actual.size !== listed.size + 1 || !(await readCandidateFile(manifestPath)).equals(bytes)) fail('Candidate tree/manifest changed during check')
  return { status: 'candidate-bytes-checked', release: 'blocked', root, manifestSha256, manifest,
    uncovered: ['supplied probe and bundle graph provenance', 'dynamic/packed modules and worker payload closure',
      'actual ABI / platform execution', 'full G7 receipt'] }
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
  if (output !== resolve(output) || parent !== dirname(output) || inside(source, output)) fail('Canonical build output must exclude source tree')
  if (!nativeNodeSupportsSdk(node.version)) fail('Candidate requires Node >= 22.19 for the Pi SDK')
  const { build } = await import(pathToFileURL(nativeLocalDependency(source, 'node_modules/esbuild/lib/main.js')))
  const result = await build({ absWorkingDir: source, entryPoints: NATIVE_ENTRIES, outdir: 'service',
    bundle: true, splitting: true, format: 'esm', platform: 'node', packages: 'external',
    // pi-runtime.ts resolves agent-runtime.mjs from the importing module's URL.
    // External SDK packages keep their own URL-relative workers and loaders.
    target: `node${node.version.slice(1)}`, outExtension: { '.js': '.mjs' }, chunkNames: 'chunk-[hash]',
    metafile: true, write: false, sourcemap: false })
  const snapshots = new Map()
  const outputs = result.outputFiles.map(file => {
    const path = packagePath(relative(join(source, 'service'), file.path).replaceAll('\\', '/'))
    snapshots.set(`service/${path}`, Buffer.from(file.contents))
    return { path, sha256: sha256(file.contents) }
  })
  const externalDependencies = [...new Set(Object.values(result.metafile.outputs).flatMap(meta =>
    meta.imports.filter(item => item.external && !isBuiltin(item.path)).map(item => item.path)))].sort()
  const receipt = { schemaVersion: 2, mode: 'single-batch-esm-splitting', outputs,
    metafile: result.metafile, externalDependencies, release: 'blocked',
    uncovered: ['computed imports/SDK dynamic loaders and worker payload closure', 'production dependency closure', 'all target execution'] }
  const receiptBytes = Buffer.from(JSON.stringify(receipt, null, 2) + '\n')
  snapshots.set('metadata/bundle-receipt.json', receiptBytes)
  verifyNativeBundle(snapshots)
  await mkdir(output, { recursive: false })
  for (const { path } of outputs) await writeFile(join(output, path), snapshots.get(`service/${path}`), { flag: 'wx' })
  await writeFile(join(output, 'bundle-receipt.json'), receiptBytes, { flag: 'wx' })
  return receipt
}
