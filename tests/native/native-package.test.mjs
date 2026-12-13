// Pure synthetic metadata/files only. No supplied Node/addon execution or user profile IO.
import test from 'node:test'
import assert from 'node:assert/strict'
import { chmod, mkdtemp, mkdir, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { NATIVE_ENTRIES, RELEASE_BLOCKERS, requiredSdkFiles, buildNativeService, checkNativeCandidate, forbiddenComponent,
  inspectNativePlan, packagePath, prepareNativeCandidate, readCandidateFile, sha256, validateNativeManifest, verifyBinaryTarget, verifyNativeBundle } from '../../scripts/native-package.mjs'
import { nativePackageCli, parseNativePackageArgs } from '../../scripts/native-package-cli.mjs'
import { auditDependencies, auditNativeWebview, auditRuntime, auditSources } from '../../scripts/native-webview-audit.mjs'

const identity = { version: 'v24.1.0', modules: '137', platform: 'linux', arch: 'x64', sha256: 'a'.repeat(64) }
function planFixture(sdkVersion = '1.4.0') {
  const paths = [
    ['bin/pion-native', 'gpui'], ['node/bin/node', 'node'],
    ...Object.keys(NATIVE_ENTRIES).map(name => [`service/${name}.mjs`, 'service']),
    ...requiredSdkFiles(sdkVersion).map(path => [path, 'sdk']),
    ...['node-probe.json', 'bundle-receipt.json', 'production-dependencies.json', 'rust-dependencies.json', 'license-evidence.json'].map(path => [`metadata/${path}`, 'metadata'])
  ]
  return { schemaVersion: 2, platform: 'linux', arch: 'x64', output: resolve('/synthetic-output/new-candidate'), node: { ...identity },
    sdk: { version: sdkVersion, hostPatchVersion: 1 }, pty: { status: 'unavailable' },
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
  const schema = JSON.parse(await readFile(new URL('../../native-runtime.manifest.schema.json', import.meta.url), 'utf8'))
  assert.equal(schema.properties.schemaVersion.const, 2)
  assert.equal(schema.additionalProperties, false)
  assert.equal(schema.properties.release.const, 'blocked')
  assert.deepEqual(schema.properties.entries.required.sort(), Object.keys(NATIVE_ENTRIES).sort())
  assert.throws(() => validateNativeManifest({ schemaVersion: 2 }), /Invalid schemaVersion/)
})

test('manifest schema declares exact SDK/host patch pairs for both Pi package identities', async () => {
  const schema = JSON.parse(await readFile(new URL('../../native-runtime.manifest.schema.json', import.meta.url), 'utf8'))
  assert.deepEqual(schema.properties.sdk.properties, { version: { enum: ['1.4.0', '1.5.2', '1.10.0'] }, hostPatchVersion: { const: 1 } })
  assert.deepEqual(schema.$defs.piPackageIdentity.properties.path.enum,
    ['pi-coding-agent', 'pi-ai'].map(name => `service/node_modules/@earendil-works/${name}/package.json`))
  assert.equal(schema.if.properties.sdk.properties.version.const, '1.4.0')
  assert.equal(schema.else.if.properties.sdk.properties.version.const, '1.5.2')
  for (const [branch, version] of [[schema.then, '1.4.0'], [schema.else.then, '1.5.2'], [schema.else.else, '1.10.0']]) {
    const item = branch.properties.files.items
    assert.equal(item.if.$ref, '#/$defs/piPackageIdentity')
    assert.equal(item.then.properties.version.const, version)
  }
})

test('ordinary launch checks real runtime entries without SDK pins or release receipts', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'pion-runtime-files-')))
  try {
    const entries = Object.fromEntries(Object.keys(NATIVE_ENTRIES).map(name => [name, `service/${name}.mjs`]))
    const paths = ['bin/pion-native', 'node/bin/node', ...Object.values(entries),
      'service/node_modules/@earendil-works/pi-coding-agent/dist/config.js',
      'service/node_modules/@earendil-works/pi-coding-agent/dist/modes/rpc/rpc-client.js']
    for (const path of paths) {
      await mkdir(dirname(join(root, path)), { recursive: true })
      await writeFile(join(root, path), 'synthetic runtime bytes')
    }
    const manifest = { schemaVersion: 2, platform: 'linux', arch: 'x64', entries,
      sdk: { version: 'future-sdk' }, pty: { status: 'unavailable' }, files: [] }
    await writeFile(join(root, 'native-runtime.manifest.json'), JSON.stringify(manifest))
    assert.equal((await checkNativeCandidate(root, { runtimeOnly: true })).status, 'candidate-runtime-ready')
    await assert.rejects(checkNativeCandidate(root), /Invalid schemaVersion/)
    for (const file of ['bin/pion-native', 'node/bin/node']) {
      await rm(join(root, file))
      await assert.rejects(checkNativeCandidate(root, { runtimeOnly: true }), { code: 'ENOENT' })
      await writeFile(join(root, file), 'synthetic runtime bytes')
    }
  } finally { await rm(root, { recursive: true, force: true }) }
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
  const oldNode = planFixture(); oldNode.node.version = 'v22.18.0'
  assert.throws(() => inspectNativePlan(oldNode), /Node >= 22.19/)
  const bad = planFixture(); bad.node.arch = 'arm64'
  assert.throws(() => inspectNativePlan(bad), /target mismatch/)
  const abi = planFixture(); abi.files.push({ ...abi.files[0], path: 'native-modules/test.node', component: 'native-module', node: { ...identity, modules: '999' } })
  assert.throws(() => inspectNativePlan(abi), /ABI mismatch/)
})

test('single-batch receipt rejects private module duplication and stripped policy exports', () => {
  const snapshots = new Map()
  const receipt = { schemaVersion: 2, mode: 'single-batch-esm-splitting', outputs: [], externalDependencies: [], metafile: { inputs: {}, outputs: {} } }
  for (const [name, source] of Object.entries(NATIVE_ENTRIES)) {
    const path = `${name}.mjs`, bytes = Buffer.from(`// fixture ${name}`)
    snapshots.set(`service/${path}`, bytes)
    receipt.outputs.push({ path, sha256: sha256(bytes) })
    receipt.metafile.outputs[`service/${path}`] = { entryPoint: source, imports: [], exports: [], inputs: {} }
  }
  receipt.metafile.outputs['service/data-migration.mjs'].exports = ['createMigrationTool', 'createNativeDataMigration']
  receipt.metafile.outputs['service/policy-client.mjs'].exports = ['recordPermissionIntent', 'takePermissionIntent']
  const setReceipt = () => snapshots.set('metadata/bundle-receipt.json', Buffer.from(JSON.stringify(receipt)))
  const chunk = 'chunk-FIXTURE.mjs', bytes = Buffer.from('// shared fixture')
  snapshots.set(`service/${chunk}`, bytes)
  receipt.outputs.push({ path: chunk, sha256: sha256(bytes) })
  const imports = [{ path: 'node:sqlite', external: true }]
  receipt.metafile.outputs[`service/${chunk}`] = { imports }
  const profile = receipt.metafile.outputs['service/profile-sidecar.mjs']
  profile.imports.push({ path: `service/${chunk}`, kind: 'dynamic-import' })
  setReceipt(); assert.equal(verifyNativeBundle(snapshots).schemaVersion, 2)
  const external = '@earendil-works/pi-coding-agent'
  imports.push({ path: external, external: true, kind: 'dynamic-import' })
  setReceipt(); assert.throws(() => verifyNativeBundle(snapshots), /dependency inventory mismatch/)
  receipt.externalDependencies.push(external)
  setReceipt(); assert.throws(() => verifyNativeBundle(snapshots), /profile-sidecar must remain independent/)
  profile.imports.length = 0
  receipt.metafile.outputs['service/agent-runtime.mjs'].imports.push({ path: `service/${chunk}` })
  setReceipt(); assert.equal(verifyNativeBundle(snapshots).schemaVersion, 2)
  receipt.outputs.at(-1).path = `chunks/${chunk}`
  setReceipt(); assert.throws(() => verifyNativeBundle(snapshots), /chunks must be alongside entries/)
  receipt.outputs.at(-1).path = chunk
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
  for (const source of ['/synthetic-sources/out/.pion-native-build-a/main/chunk.mjs', '/synthetic-sources/profile/state.bin', '/synthetic-sources/state.tmp']) {
    const plan = planFixture(); plan.files[2].source = resolve(source)
    assert.throws(() => inspectNativePlan(plan), /Excluded/)
  }
  for (const path of ['bin/pion-native', ...requiredSdkFiles('1.4.0'), 'metadata/license-evidence.json']) {
    const plan = planFixture(); plan.files.find(file => file.path === path).path = path.toUpperCase()
    assert.throws(() => inspectNativePlan(plan), /controlled layout|Case-colliding|Missing explicit/)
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
  const root = await mkdtemp(join(await realpath(tmpdir()), 'pion-package-fixture-'))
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
  const root = await mkdtemp(join(await realpath(tmpdir()), 'pion-package-closure-'))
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

test('plan requires the exact supported version and matching per-version catalog entries', () => {
  const plan = planFixture('1.5.2')
  assert.equal(inspectNativePlan(plan).status, 'pending')
  plan.files = plan.files.filter(file => !file.path.endsWith('/pi-ai-schemas.js'))
  assert.throws(() => inspectNativePlan(plan), /Missing explicit.*pi-ai-schemas/)
  for (const version of ['1.5.3', '^1.5.2', 'latest']) {
    plan.sdk.version = version
    assert.throws(() => inspectNativePlan(plan), /Pinned SDK/)
  }
})

for (const [sdkVersion, sdkModules] of [
  ['1.4.0', process.env.PION_TEST_SDK_140_NODE_MODULES],
  ['1.10.0', process.env.PION_TEST_SDK_1100_NODE_MODULES ?? fileURLToPath(new URL('../../node_modules/', import.meta.url))],
  ['1.5.2', process.env.PION_TEST_SDK_152_NODE_MODULES]
]) test(`temporary mixed fixture (${sdkVersion}) binds checked bytes and rejects tampering`, {
  skip: process.platform !== 'linux' || (!sdkModules && `Set PION_TEST_SDK_${sdkVersion.replaceAll('.', '')}_NODE_MODULES to an offline patched SDK fixture`)
}, async () => {
  // SDK payloads are copied from already-staged packages; no code is imported or run.
  // GPUI, Node, probe, bundle and license evidence are synthetic.
  const root = await mkdtemp(join(await realpath(tmpdir()), 'pion-package-roundtrip-'))
  try {
    const plan = planFixture(sdkVersion); plan.output = join(root, 'candidate')
    const sourceRoot = join(root, 'inputs')
    await mkdir(sourceRoot)
    const put = async (path, value, options = {}) => {
      const bytes = Buffer.isBuffer(value) ? value : Buffer.from(JSON.stringify(value))
      let file = plan.files.find(file => file.path === path)
      if (!file) { file = { path, executable: false, license: 'MIT', provenance: 'synthetic fixture', version: '1', ...options }; plan.files.push(file) }
      Object.assign(file, { source: join(sourceRoot, String(plan.files.indexOf(file))), size: bytes.length, sha256: sha256(bytes) })
      await writeFile(file.source, bytes)
      return { path, sha256: file.sha256 }
    }
    const elf = Buffer.alloc(64)
    Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1]).copy(elf); elf.writeUInt16LE(62, 18)
    await put('bin/pion-native', elf)
    plan.node.sha256 = (await put('node/bin/node', elf)).sha256
    await put('metadata/node-probe.json', plan.node)
    const bundle = { schemaVersion: 2, mode: 'single-batch-esm-splitting', outputs: [], externalDependencies: [], metafile: { inputs: {}, outputs: {} } }
    for (const [name, entryPoint] of Object.entries(NATIVE_ENTRIES)) {
      const path = `${name}.mjs`
      const exports = name === 'data-migration' ? ['createMigrationTool', 'createNativeDataMigration']
        : name === 'policy-client' ? ['recordPermissionIntent', 'takePermissionIntent'] : []
      const { sha256 } = await put(`service/${path}`, Buffer.from(`// fixture ${name}`))
      bundle.outputs.push({ path, sha256 }); bundle.metafile.outputs[`service/${path}`] = { entryPoint, exports, imports: [] }
    }
    await put('metadata/bundle-receipt.json', bundle)
    const notice = { license: 'MIT', ...await put('licenses/fixture.txt', Buffer.from('Fixture notice only'), { component: 'license' }) }
    const component = (ecosystem, name, version, files, extra = {}) => ({ id: name, ecosystem, name, version,
      declared: 'MIT', selected: 'MIT', files, notices: [notice], sources: [], ...extra })
    const crate = { name: 'fixture-crate', version: '1', license: 'MIT', checksum: 'b'.repeat(64) }
    const components = [component('cargo', crate.name, crate.version, ['bin/pion-native'], { checksum: crate.checksum }),
      component('runtime', 'node', plan.node.version, ['node/bin/node'], { identity: plan.node }),
      component('project', 'fixture-project', '1', Object.keys(NATIVE_ENTRIES).map(name => `service/${name}.mjs`))]
    const npm = []
    const sdkFiles = requiredSdkFiles(sdkVersion)
    const sdkInput = path => readFile(join(sdkModules, path.slice('service/node_modules/'.length)))
    for (const [name, version] of [['@earendil-works/pi-coding-agent', sdkVersion], ['@earendil-works/pi-ai', sdkVersion], ['typebox', sdkVersion === '1.10.0' ? '1.3.27' : '1.3.7']]) {
      const files = sdkFiles.filter(path => path.startsWith(`service/node_modules/${name}/`))
      npm.push({ name, version, license: 'MIT' })
      components.push(component('npm', name, version, files))
      for (const path of files) await put(path, await sdkInput(path), { version })
    }
    await put('metadata/production-dependencies.json', npm)
    await put('metadata/rust-dependencies.json', [crate])
    await put('metadata/license-evidence.json', { schemaVersion: 1, target: { platform: 'linux', arch: 'x64' }, components })
    const aiPackage = sdkFiles.find(path => path.endsWith('/pi-ai/package.json'))
    const aiIdentity = await sdkInput(aiPackage)
    await put(aiPackage, { ...JSON.parse(aiIdentity), version: sdkVersion === '1.4.0' ? '1.5.2' : '1.4.0' })
    await assert.rejects(prepareNativeCandidate(plan), /catalog SDK version unsupported or mismatched/)
    await put(aiPackage, aiIdentity)
    const catalogPayload = sdkFiles.find(path => path.endsWith('/providers/model-schema.js'))
    const pinned = await sdkInput(catalogPayload)
    await put(catalogPayload, Buffer.concat([pinned, Buffer.from('\n// modified')]))
    await assert.rejects(prepareNativeCandidate(plan), /catalog SDK source mismatch/)
    await put(catalogPayload, pinned)
    const prepared = await prepareNativeCandidate(plan)
    await assert.rejects(prepareNativeCandidate(plan), { code: 'EEXIST' })
    const args = ['--check', '--candidate', plan.output, '--manifest-sha256', prepared.manifestSha256]
    const checked = await nativePackageCli(args)
    assert.equal(checked.root, plan.output)
    assert.equal(checked.release, 'blocked')
    assert.equal(checked.manifestSha256, prepared.manifestSha256)
    assert.equal(checked.manifest.files.some(file => Object.hasOwn(file, 'source')), false)
    await assert.rejects(checkNativeCandidate(plan.output, { expectedManifestSha256: '0'.repeat(64) }), /digest mismatch/)
    const alias = join(root, 'alias')
    await symlink(plan.output, alias, 'dir')
    await assert.rejects(checkNativeCandidate(alias), /Canonical candidate root/)
    const extra = join(plan.output, '.pion-native-build-fixture')
    await mkdir(extra)
    await assert.rejects(nativePackageCli(args), /Unlisted/)
    await rm(extra, { recursive: true })
    const payload = join(plan.output, sdkFiles.find(path => path.endsWith('template.html')))
    await chmod(payload, 0o755)
    await assert.rejects(nativePackageCli(args), /executable mode mismatch/)
    await chmod(payload, 0o644)
    await writeFile(payload, 'modified SDK payload')
    await assert.rejects(nativePackageCli(args), /sha256\/size mismatch/)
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
    const active = join(root, 'entry.mts')
    await writeFile(active, `import type { BrowserWindow } from 'electron';
      const code = 'require("electron")';
      const normal = () => import('@earendil-works/pi-coding-agent');
      import.meta.resolve('electron');
      require.resolve('react-dom/server');
      import retired = require('./src/preload/index');`)
    const source = await auditSources([{ path: active, category: 'active-native' }])
    assert.equal(source.status, 'fail')
    assert.deepEqual(source.findings.filter(finding => finding.kind === 'active-forbidden-import').map(finding => finding.dependency),
      ['electron', 'react-dom/server', './src/preload/index'])
    const manifest = join(root, 'package.json')
    await writeFile(manifest, JSON.stringify({ name: 'fixture', version: '1.0.0', peerDependencies: { alias: 'npm:electron@1.2.3' } }))
    assert.equal((await auditDependencies({ productionManifests: [manifest] })).status, 'fail')
    assert.equal((await auditDependencies({ comparisonManifests: [manifest] })).status, 'pending')
    const snapshot = join(root, 'runtime.json')
    await writeFile(snapshot, JSON.stringify({ pid: 123, capturedAt: 'fixture', executable: '/fixture/Electron', mappings: [] }))
    assert.equal((await auditRuntime({ snapshots: [snapshot] })).status, 'fail')
  } finally { await rm(root, { recursive: true, force: true }) }
})
