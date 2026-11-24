import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { chmod, lstat, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { parse } from 'yaml'
import { beforePack } from '../../scripts/node-runtime-before-pack.mjs'

const require = createRequire(import.meta.url)
const { Arch } = require('builder-util')
const { getFileMatchers } = require('app-builder-lib/out/fileMatcher')
const { resolveFunction } = require('app-builder-lib/out/util/resolve')

async function fixture(root, platform, arch) {
  const destination = join(root, 'build', 'node-runtime', `${platform}-${arch}`)
  const executable = platform === 'win32' ? join(destination, 'node.exe') : join(destination, 'bin', 'node')
  await mkdir(platform === 'win32' ? destination : join(destination, 'bin'), { recursive: true })
  const contents = Buffer.from(`fixture only ${platform} ${arch}`)
  await writeFile(executable, contents)
  await chmod(executable, 0o755)
  const manifest = { version: 'v24.22.2', sha256: createHash('sha256').update(contents).digest('hex'), platform, arch, source: 'fixture', signature: 'fixture', license: 'fixture' }
  await writeFile(join(destination, 'manifest.json'), JSON.stringify(manifest))
  return { destination, executable, manifest }
}

async function withRoot(run) {
  const root = await mkdtemp(join(tmpdir(), 'pion-node-packaging-'))
  try { await run(root) } finally { await rm(root, { recursive: true, force: true }) }
}

function context(root, platform, arch, config = {}) {
  return { electronPlatformName: platform, arch, packager: { projectDir: root, config } }
}

test('builder hook selects the actual target and replaces only its own resource for subsequent targets', async () => withRoot(async (root) => {
  assert.equal(Arch.ia32, 0); assert.equal(Arch.x64, 1); assert.equal(Arch.armv7l, 2); assert.equal(Arch.arm64, 3); assert.equal(Arch.universal, 4)
  const yaml = parse(await readFile(new URL('../../electron-builder.yml', import.meta.url), 'utf8'))
  assert.equal(yaml.beforePack, './scripts/node-runtime-before-pack.mjs')
  assert.equal(await resolveFunction('module', yaml.beforePack, 'beforePack', process.cwd()), beforePack)
  const linux = await fixture(root, 'linux', 'x64')
  const windows = await fixture(root, 'win32', 'arm64')
  const mac = await fixture(root, 'darwin', 'arm64')
  const config = { extraResources: { from: 'assets', to: 'assets' } }
  for (const [platform, arch, artifact] of [['linux', Arch.x64, linux], ['win32', Arch.arm64, windows], ['darwin', Arch.arm64, mac]]) {
    await beforePack(context(root, platform, arch, config))
    assert.deepEqual(config.extraResources, [{ from: 'assets', to: 'assets' }, { from: artifact.destination, to: 'node' }])
    const matchers = getFileMatchers(config, 'extraResources', join(root, 'resources'), {
      defaultSrc: root, globalOutDir: join(root, 'dist'), customBuildOptions: {}, macroExpander: (value) => value,
    })
    assert.equal(matchers.at(-1).from, artifact.destination)
    assert.equal(matchers.at(-1).to, join(root, 'resources', 'node'))
  }
}))

test('desktop packaging matcher excludes native dev staging and unrelated out siblings', async () => withRoot(async (root) => {
  await fixture(root, 'linux', 'x64')
  const config = parse(await readFile(new URL('../../electron-builder.yml', import.meta.url), 'utf8'))
  await beforePack(context(root, 'linux', Arch.x64, config))
  const [matcher] = getFileMatchers(config, 'files', join(root, 'app'), {
    defaultSrc: root, globalOutDir: join(root, 'dist'), customBuildOptions: {}, macroExpander: value => value
  })
  const filter = matcher.createFilter()
  for (const [path, accepted] of [['out/main/index.js', true], ['out/preload/index.js', true],
    ['out/renderer/index.html', true], ['out/.pion-native-build-fixture/main/index.js', false], ['out/tmp/debug.js', false]]) {
    const file = join(root, path)
    await mkdir(join(file, '..'), { recursive: true })
    await writeFile(file, 'synthetic')
    assert.equal(filter(file, await lstat(file)), accepted, path)
  }
}))

test('missing, wrong-target, malformed and tampered artifacts fail before changing resources', async () => withRoot(async (root) => {
  const config = { extraResources: ['assets/**/*'] }
  const ctx = context(root, 'win32', Arch.x64, config)
  await assert.rejects(beforePack(ctx), /ENOENT/)
  const artifact = await fixture(root, 'win32', 'x64')
  const manifestPath = join(artifact.destination, 'manifest.json')
  await writeFile(manifestPath, JSON.stringify({ ...artifact.manifest, arch: 'arm64' }))
  await assert.rejects(beforePack(ctx), /identity/)
  await writeFile(manifestPath, '{')
  await assert.rejects(beforePack(ctx), SyntaxError)
  await writeFile(manifestPath, JSON.stringify(artifact.manifest))
  await writeFile(artifact.executable, 'tampered')
  await assert.rejects(beforePack(ctx), /sha256 mismatch/)
  assert.deepEqual(config.extraResources, ['assets/**/*'])
}))

test('unsupported targets, concurrent packing and a conflicting node destination fail closed', async () => withRoot(async (root) => {
  for (const arch of [Arch.ia32, Arch.armv7l, Arch.universal, 'x64', 99]) {
    await assert.rejects(beforePack(context(root, 'linux', arch)), /unsupported target/)
  }
  await assert.rejects(beforePack(context(root, 'freebsd', Arch.x64)), /unsupported target/)
  await assert.rejects(beforePack(context(root, 'linux', Arch.x64, { concurrency: { jobs: 2 } })), /concurrent/)
  await fixture(root, 'linux', 'x64')
  const config = { extraResources: [{ from: 'other', to: 'node/bin' }] }
  await assert.rejects(beforePack(context(root, 'linux', Arch.x64, config)), /already targets node/)
  assert.deepEqual(config.extraResources, [{ from: 'other', to: 'node/bin' }])
}))
