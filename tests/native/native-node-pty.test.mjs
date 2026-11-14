import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { chmod, mkdir, mkdtemp, readFile, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import {
  checkNativeNodePty, createNativeNodePtyLoader, prepareNativeNodePty,
  probeNodePtyNode, validateNodePtyExecutable, validateNodePtyIdentity, validateNodePtyManifest,
} from '../../scripts/native-node-pty.mjs'

const sha256 = data => createHash('sha256').update(data).digest('hex')
// Metadata fixtures carry no compatibility claim. No test executes a Node candidate or addon.
const identity = { version: 'v24.0.0', modules: '137', platform: 'linux', arch: 'x64', sha256: 'a'.repeat(64) }

async function fixture(root, node = identity, nativeDirectory = 'build/Release') {
  const sourceRoot = join(root, 'source')
  const manifestPath = join(root, 'candidate.json')
  const contents = new Map([
    ['package.json', JSON.stringify({ name: 'node-pty', version: '1.1.0', main: 'lib/index.js' })],
    ['lib/index.js', 'throw new Error("fixture must never be loaded")'],
    ['lib/utils.js', '// private fixture JS'],
    [`${nativeDirectory}/pty.node`, Buffer.from([0, 255, 1, 128, 13, 10])],
    ...(node.platform === 'win32' ? [
      [`${nativeDirectory}/conpty.node`, 'conpty fixture'],
      [`${nativeDirectory}/conpty_console_list.node`, 'console list fixture'],
      [`${nativeDirectory}/conpty.dll`, 'dll fixture'],
    ] : [[`${nativeDirectory}/spawn-helper`, 'helper fixture, never executed']]),
  ])
  const files = []
  for (const [path, value] of contents) {
    const bytes = Buffer.from(value)
    const executable = path.endsWith('/spawn-helper')
    await mkdir(dirname(join(sourceRoot, path)), { recursive: true })
    await writeFile(join(sourceRoot, path), bytes)
    files.push({ path, size: bytes.length, sha256: sha256(bytes), executable })
  }
  const manifest = { schemaVersion: 1, node, packageVersion: '1.1.0', entry: 'lib/index.js', nativeDirectory, files }
  await writeFile(manifestPath, JSON.stringify(manifest))
  return { sourceRoot, manifest: manifestPath, addonRoot: join(root, 'private-addon'), identity: node, data: manifest, contents }
}

async function withRoot(body) {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-pty-'))
  try { await body(root) } finally { await rm(root, { recursive: true, force: true }) }
}

test('pure identity and explicit target-platform paths reject unknown or mismatched ABI', () => {
  assert.deepEqual(validateNodePtyIdentity(identity), identity)
  for (const change of [{ modules: undefined }, { modules: 'unknown' }, { version: 'latest' }, { platform: 'freebsd' }, { arch: 'ia32' }, { sha256: '' }, { electron: '44' }]) {
    assert.throws(() => validateNodePtyIdentity({ ...identity, ...change }), /identity/)
  }
  for (const change of [{ modules: '138' }, { arch: 'arm64' }, { platform: 'darwin' }, { sha256: 'b'.repeat(64) }]) {
    assert.throws(() => validateNodePtyIdentity(identity, { ...identity, ...change }), /mismatch/)
  }
  assert.equal(validateNodePtyExecutable('C:\\runtime\\node.exe', 'win32'), 'C:\\runtime\\node.exe')
  assert.equal(validateNodePtyExecutable('/opt/runtime/node', 'darwin'), '/opt/runtime/node')
  assert.throws(() => validateNodePtyExecutable('C:\\runtime\\node.exe', 'linux'), /absolute/)
  assert.throws(() => validateNodePtyExecutable('node', 'win32'), /absolute/)
  assert.throws(() => validateNodePtyExecutable('/node', 'unknown'), /platform/)
})

test('private staging preserves raw binary bytes and checks every JS/helper/hash without require', () => withRoot(async root => {
  const options = await fixture(root)
  const sourceBefore = await readFile(join(options.sourceRoot, 'build/Release/pty.node'))
  const result = await prepareNativeNodePty(options)
  assert.equal(result.entry, join(options.addonRoot, 'lib/index.js'))
  assert.deepEqual(await readFile(join(options.addonRoot, 'build/Release/pty.node')), sourceBefore)
  assert.deepEqual(await readFile(join(options.sourceRoot, 'build/Release/pty.node')), sourceBefore)
  assert.equal(result.manifestSha256, sha256(await readFile(options.manifest)))
  await checkNativeNodePty({ ...options, manifestSha256: result.manifestSha256 })
  await assert.rejects(prepareNativeNodePty(options), /EEXIST/)
  await assert.rejects(checkNativeNodePty({ ...options, manifestSha256: '0'.repeat(64) }), /Manifest sha256/)
  await assert.rejects(checkNativeNodePty({ ...options, identity: { ...identity, modules: '138' } }), /ABI mismatch/)
  await writeFile(join(options.addonRoot, 'lib/utils.js'), 'tampered')
  await assert.rejects(checkNativeNodePty(options), /sha256\/size mismatch/)
}))

test('manifest denies traversal, multiple candidate fallbacks, case collisions and budgets', () => withRoot(async root => {
  const { data } = await fixture(root)
  const changed = file => ({ ...data, files: [...data.files, file] })
  const base = { size: 1, sha256: '0'.repeat(64), executable: false }
  for (const path of ['../pty.node', '/pty.node', 'lib/../pty.node', 'lib\\x.js', 'C:/pty.node', 'build/Debug/pty.node', 'prebuilds/linux-arm64/pty.node', 'lib/build/Release/pty.node']) {
    assert.throws(() => validateNodePtyManifest(changed({ ...base, path }), identity), /path|layout/)
  }
  assert.throws(() => validateNodePtyManifest(changed({ ...base, path: 'LIB/index.js' }), identity), /layout|colliding/)
  assert.throws(() => validateNodePtyManifest(changed({ ...base, path: 'lib/INDEX.js' }), identity), /colliding/)
  assert.throws(() => validateNodePtyManifest(changed({ ...base, path: 'lib/x.js', size: 65 * 1024 * 1024 }), identity), /budget/)
  assert.throws(() => validateNodePtyManifest({ ...data, nativeDirectory: 'prebuilds/darwin-x64' }, identity), /target/)
  assert.throws(() => validateNodePtyManifest({ ...data, files: data.files.filter(file => !file.path.endsWith('spawn-helper')) }, identity), /Missing/)
  assert.throws(() => validateNodePtyManifest({ ...data, auth: 'secret' }, identity), /manifest/)
}))

test('candidate hash, shared dependency destination and source nesting are rejected before staging', () => withRoot(async root => {
  const options = await fixture(root)
  await assert.rejects(prepareNativeNodePty({ ...options, addonRoot: join(root, 'node_modules/private-pty') }), /outside shared node_modules/)
  await assert.rejects(prepareNativeNodePty({ ...options, addonRoot: join(options.sourceRoot, 'nested') }), /separate from source/)
  await writeFile(join(options.sourceRoot, 'build/Release/pty.node'), 'wrong ABI candidate bytes')
  await assert.rejects(prepareNativeNodePty(options), /Candidate sha256\/size/)
  await assert.rejects(readFile(join(options.addonRoot, 'manifest.json')), /ENOENT/)
}))

test('unlisted fallback, changed manifest and symlink candidates remain rejected', () => withRoot(async root => {
  const options = await fixture(root)
  await prepareNativeNodePty(options)
  const debug = join(options.addonRoot, 'build/Debug')
  await mkdir(debug)
  await writeFile(join(debug, 'pty.node'), 'other ABI')
  await assert.rejects(checkNativeNodePty(options), /Unlisted/)
  await rm(debug, { recursive: true })
  const file = join(options.addonRoot, 'lib/utils.js')
  await rm(file)
  // Windows symlink privileges differ; platform-specific behavior is a separate target gate.
  if (process.platform !== 'win32') {
    await symlink(join(options.sourceRoot, 'lib/utils.js'), file)
    await assert.rejects(checkNativeNodePty(options), /symlink/)
    await rm(file)
  }
  await writeFile(file, '// private fixture JS')
  if (process.platform !== 'win32') {
    await chmod(join(options.addonRoot, 'build/Release/spawn-helper'), 0o644)
    await assert.rejects(checkNativeNodePty(options), /executable mode/)
  }
  await writeFile(join(options.addonRoot, 'manifest.json'), '{}')
  await assert.rejects(checkNativeNodePty(options), /manifest/)
}))

test('explicit Windows/macOS prebuild layouts stage metadata fixtures without host or ABI fallback', () => withRoot(async root => {
  for (const platform of ['win32', 'darwin']) {
    const target = join(root, platform)
    await mkdir(target)
    const node = { ...identity, platform, arch: 'arm64' }
    const options = await fixture(target, node, `prebuilds/${platform}-arm64`)
    const result = await prepareNativeNodePty(options)
    assert.equal(result.nativeDirectory, join(options.addonRoot, `prebuilds/${platform}-arm64`))
    await checkNativeNodePty(options)
    await assert.rejects(checkNativeNodePty({ ...options, identity }), /ABI mismatch/)
  }
}))

test('loader construction is inert and active identity mismatch rejects before require; probe refuses cross-target', async () => {
  const loader = createNativeNodePtyLoader({ addonRoot: '/absent-addon', nodeExecutable: '/absent-node', identity: { ...identity, version: 'v0.0.1' } })
  assert.equal(typeof loader, 'function')
  await assert.rejects(loader(), /Active Node identity\/ABI/)
  const platform = process.platform === 'win32' ? 'linux' : 'win32'
  await assert.rejects(probeNodePtyNode({ executable: platform === 'win32' ? 'C:\\node.exe' : '/node', platform, arch: 'x64' }), /cross-target/)
})
