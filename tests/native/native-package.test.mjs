// Pure synthetic metadata/files only. No supplied Node/addon execution or user profile IO.
import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { NATIVE_ENTRIES, RELEASE_BLOCKERS, buildNativeService, checkNativeCandidate, forbiddenComponent,
  inspectNativePlan, packagePath, prepareNativeCandidate, readCandidateFile, sha256, validateNativeManifest, verifyBinaryTarget, verifyNativeBundle } from '../../scripts/native-package.mjs'
import { nativePackageCli, parseNativePackageArgs } from '../../scripts/native-package-cli.mjs'
import { auditNativeWebview, auditRuntime, auditSources } from '../../scripts/native-webview-audit.mjs'

const identity = { version: 'v24.1.0', modules: '137', platform: 'linux', arch: 'x64', sha256: 'a'.repeat(64) }
function planFixture() {
  const paths = [
    ['bin/pion-native', 'gpui'], ['node/bin/node', 'node'],
    ...Object.keys(NATIVE_ENTRIES).map(name => [`service/${name}.mjs`, 'service']),
    ...['package.json', 'dist/modes/rpc/rpc-client.js', 'dist/modes/rpc/rpc-client.d.ts'].map(path => [`service/node_modules/@earendil-works/pi-coding-agent/${path}`, 'sdk']),
    ...['node-probe.json', 'bundle-receipt.json', 'production-dependencies.json', 'rust-dependencies.json', 'license-evidence.json'].map(path => [`metadata/${path}`, 'metadata'])
  ]
  return { schemaVersion: 2, platform: 'linux', arch: 'x64', output: resolve('/synthetic-output/new-candidate'), node: { ...identity },
    sdk: { version: '1.4.0', hostPatchVersion: 1 }, pty: { status: 'unavailable' },
    files: paths.map(([path, component], index) => ({ path, component, source: resolve('/synthetic-sources', `${index}.fixture`),
      version: component === 'node' ? identity.version : '1.4.0', size: 1, sha256: identity.sha256,
      executable: component === 'node' || component === 'gpui', license: 'MIT', provenance: 'synthetic fixture' })) }
}

test('default modes stay pending, require explicit prepare/build and never assume a candidate', async () => {
  assert.equal((await nativePackageCli([])).status, 'pending')
  assert.equal(parseNativePackageArgs([]).mode, 'inspect')
  assert.throws(() => parseNativePackageArgs(['--build']), /authorize-build/)
  assert.throws(() => parseNativePackageArgs(['--prepare']), /input/)
  assert.throws(() => parseNativePackageArgs(['--prepare', '--build']), /one explicit/)
  await assert.rejects(buildNativeService({}), /authorize-build/)
  const audit = await auditNativeWebview()
  assert.equal(audit.status, 'pending')
  for (const layer of Object.values(audit.layers)) assert.equal(layer.status, 'pending')
  assert.equal((await auditRuntime()).investigated.length, 0)
})

test('manifest schema 2 defines exact entry identities and hard release blocker', async () => {
  const schema = JSON.parse((await readCandidateFile(resolve('native-runtime.manifest.schema.json'))).toString('utf8'))
  assert.equal(schema.properties.schemaVersion.const, 2)
  assert.equal(schema.additionalProperties, false)
  assert.equal(schema.properties.release.const, 'blocked')
  assert.deepEqual(schema.properties.entries.required.sort(), Object.keys(NATIVE_ENTRIES).sort())
  assert.throws(() => validateNativeManifest({ schemaVersion: 2 }), /Invalid schemaVersion/)
})

test('schema 2 inspect validates explicit supplied target facts without touching source bytes', () => {
  assert.equal(inspectNativePlan(planFixture()).release, 'blocked')
  for (const platform of ['linux', 'darwin', 'win32']) {
    const plan = planFixture()
    plan.platform = plan.node.platform = platform
    if (platform === 'win32') {
      plan.files.find(file => file.component === 'node').path = 'node/node.exe'
      plan.files.find(file => file.component === 'gpui').path = 'bin/pion-native.exe'
    }
    assert.equal(inspectNativePlan(plan).platform, platform)
  }
  const bad = planFixture(); bad.node.arch = 'arm64'
  assert.throws(() => inspectNativePlan(bad), /target mismatch/)
  const abi = planFixture(); abi.files.push({ ...abi.files[0], path: 'native-modules/test.node', component: 'native-module', node: { ...identity, modules: '999' } })
  assert.throws(() => inspectNativePlan(abi), /ABI mismatch/)
})

test('single-batch receipt rejects private module duplication and stripped policy exports', () => {
  const snapshots = new Map()
  const receipt = { schemaVersion: 2, mode: 'single-batch-esm-splitting', outputs: [], metafile: { inputs: {}, outputs: {} } }
  for (const [name, source] of Object.entries(NATIVE_ENTRIES)) {
    const path = `${name}.mjs`, bytes = Buffer.from(`// fixture ${name}`)
    snapshots.set(`service/${path}`, bytes)
    receipt.outputs.push({ path, sha256: sha256(bytes) })
    receipt.metafile.outputs[`service/${path}`] = { entryPoint: source, imports: [], exports: [], inputs: {} }
  }
  receipt.metafile.outputs['service/data-migration.mjs'].exports = ['createMigrationTool', 'captureInstallationGuard']
  receipt.metafile.outputs['service/policy-client.mjs'].exports = ['recordPermissionIntent', 'takePermissionIntent']
  const setReceipt = () => snapshots.set('metadata/bundle-receipt.json', Buffer.from(JSON.stringify(receipt)))
  setReceipt(); assert.equal(verifyNativeBundle(snapshots).schemaVersion, 2)
  for (const name of ['agent-sidecar', 'agent-runtime']) receipt.metafile.outputs[`service/${name}.mjs`].inputs['private-identity.ts'] = { bytesInOutput: 1 }
  setReceipt(); assert.throws(() => verifyNativeBundle(snapshots), /Duplicated private module/)
  delete receipt.metafile.outputs['service/agent-runtime.mjs'].inputs['private-identity.ts']
  receipt.metafile.outputs['service/policy-client.mjs'].exports.pop()
  setReceipt(); assert.throws(() => verifyNativeBundle(snapshots), /exports stripped/)
})

test('binary machine identities are explicit and unknown/universal formats stay unavailable', () => {
  const elf = Buffer.alloc(64)
  Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1]).copy(elf)
  elf.writeUInt16LE(62, 18)
  assert.equal(verifyBinaryTarget(elf, identity).arch, 'x64')
  assert.throws(() => verifyBinaryTarget(elf, { platform: 'linux', arch: 'arm64' }), /unavailable/)
  const pe = Buffer.alloc(128); pe.write('MZ'); pe.writeUInt32LE(64, 60)
  pe.write('PE\0\0', 64); pe.writeUInt16LE(0xaa64, 68)
  assert.equal(verifyBinaryTarget(pe, { platform: 'win32', arch: 'arm64' }).arch, 'arm64')
  const mach = Buffer.alloc(32); mach.writeUInt32LE(0xfeedfacf); mach.writeUInt32LE(0x01000007, 4)
  assert.equal(verifyBinaryTarget(mach, { platform: 'darwin', arch: 'x64' }).arch, 'x64')
  assert.throws(() => verifyBinaryTarget(Buffer.from('archive'), identity), /unavailable/)
})

test('paths, sensitive payloads, forbidden engines, missing provenance and identity collisions reject', () => {
  for (const path of ['../escape', '/absolute', 'a\\b', 'a//b', 'a/./b', 'a:b']) assert.throws(() => packagePath(path))
  for (const name of ['Electron Framework', 'libchromium', 'wry', 'cef', 'WebKitGTK', 'WebView2Loader.dll', 'WKWebView', 'react-dom', '@xterm/xterm']) assert.equal(forbiddenComponent(name), true)
  for (const path of ['service/node_modules/electron/index.js', 'service/auth.json', 'service/settings.json', 'service/credentials.json']) {
    const plan = planFixture(); plan.files[2].path = path
    assert.throws(() => inspectNativePlan(plan), /Excluded/)
  }
  const unknown = planFixture(); unknown.files[0].license = 'pending'
  assert.throws(() => inspectNativePlan(unknown), /metadata/)
  const missing = planFixture(); missing.files.pop()
  assert.throws(() => inspectNativePlan(missing), /Missing explicit/)
  const duplicate = planFixture(); duplicate.files.push({ ...duplicate.files[0], path: duplicate.files[0].path.toUpperCase() })
  assert.throws(() => inspectNativePlan(duplicate), /colliding/)
  const overlap = planFixture(); overlap.output = resolve('/synthetic-sources/output')
  assert.throws(() => inspectNativePlan(overlap), /source directory/)
})

test('only explicit fixture bytes are read; checksum mismatch precedes output creation', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-package-fixture-'))
  try {
    await mkdir(join(root, 'source'))
    const source = join(root, 'source', 'fixture')
    await writeFile(source, 'fixture')
    assert.equal(sha256(await readCandidateFile(source)), sha256('fixture'))
    const plan = planFixture(); plan.output = join(root, 'new-candidate'); plan.files[0].source = source
    await assert.rejects(prepareNativeCandidate(plan), /sha256\/size mismatch/)
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('actual candidate allowlist rejects unlisted payloads before claiming a closed package', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-package-closure-'))
  try {
    const { output: _output, ...plan } = planFixture()
    const manifest = { ...plan, files: plan.files.map(({ source: _source, ...file }) => file),
      entries: Object.fromEntries(Object.keys(NATIVE_ENTRIES).map(name => [name, `service/${name}.mjs`])),
      release: 'blocked', blockers: [...RELEASE_BLOCKERS] }
    await writeFile(join(root, 'native-runtime.manifest.json'), JSON.stringify(manifest))
    await writeFile(join(root, 'unlisted.zip'), 'synthetic archive')
    await assert.rejects(checkNativeCandidate(root), /Unlisted/)
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('documentation and deletion regressions are separately classified; comments provide no closure proof', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-package-audit-'))
  try {
    const path = join(root, 'history.md')
    await writeFile(path, 'Historical Electron/WebView removal record')
    const layer = await auditSources([{ path, category: 'documentation-history', reason: 'historical plan fixture' }])
    assert.equal(layer.status, 'pending')
    assert.equal(layer.investigated[0].kind, 'documentation-history')
    assert.equal(layer.findings[0].kind, 'text-mention-review')
    const snapshot = join(root, 'runtime.json')
    await writeFile(snapshot, JSON.stringify({ pid: 123, capturedAt: 'fixture', executable: '/fixture/Electron', mappings: [] }))
    assert.equal((await auditRuntime({ snapshots: [snapshot] })).status, 'fail')
  } finally { await rm(root, { recursive: true, force: true }) }
})
