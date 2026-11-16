import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { nativeBuildRuntime, nativeCatalogArguments, nativeRuntimeConfig, nativeWorkspaceArguments } from '../../scripts/native-dev-runtime.mjs'

test('background image is explicit local UI configuration and excluded from probe', () => {
  const config = { backgroundImage: '/local images/preview.png' }
  assert.deepEqual(nativeWorkspaceArguments([], config).argv, ['--background-image', config.backgroundImage])
  assert.deepEqual(nativeWorkspaceArguments(['--background-image', '/override.png'], config).argv, ['--background-image', '/override.png'])
  assert.deepEqual(nativeWorkspaceArguments(['--probe-only'], config).argv, ['--probe-only'])
  assert.throws(() => nativeWorkspaceArguments(['--probe-only', '--background-image', '/image.png']), /excludes background/)
  assert.throws(() => nativeWorkspaceArguments([], { backgroundImage: 'relative.png' }), /absolute/)
  assert.throws(() => nativeWorkspaceArguments(['--background-image', '/a.png', '--background-image', '/b.png']), /duplicate/)
  assert.equal(nativeBuildRuntime('/unused', {}, config).env.backgroundImage, undefined)
})

test('video selection uses explicit local helpers and media overrides', () => {
  const config = { backgroundImage: '/image.png', ffmpegPath: '/ffmpeg', ffprobePath: '/ffprobe' }
  assert.deepEqual(nativeWorkspaceArguments(['--background-video', '/video.mp4'], config).argv,
    ['--background-video', '/video.mp4', '--ffmpeg', '/ffmpeg', '--ffprobe', '/ffprobe'])
  assert.deepEqual(nativeWorkspaceArguments(['--background-image', '/override.png'], { ...config, backgroundImage: undefined, backgroundVideo: '/video.mp4' }).argv,
    ['--background-image', '/override.png'])
  assert.deepEqual(nativeWorkspaceArguments(['--probe-only'], config).argv, ['--probe-only'])
  for (const args of [
    ['--background-video', '/video.mp4'], ['--ffmpeg', '/ffmpeg'],
    ['--probe-only', '--ffprobe', '/ffprobe'], ['--background-video', '/a', '--background-video', '/b'],
    ['--background-image', '/a', '--background-video', '/b'], ['--background-video', '/a', '--ffmpeg', 'relative', '--ffprobe', '/ffprobe']
  ]) assert.throws(() => nativeWorkspaceArguments(args))
  assert.throws(() => nativeWorkspaceArguments([], { backgroundImage: '/image', backgroundVideo: '/video' }), /mutually exclusive/)
})

test('catalog argv is paired, lexical, optional and credential independent', () => {
  assert.deepEqual(nativeCatalogArguments({}), [])
  const roots = { catalogCodingRoot: '/public coding/./package', catalogAiRoot: '/public/../ai' }
  assert.deepEqual(nativeCatalogArguments(roots), ['--catalog-coding-root', roots.catalogCodingRoot, '--catalog-ai-root', roots.catalogAiRoot])
  for (const config of [
    { catalogCodingRoot: '/coding' }, { catalogAiRoot: '/ai' },
    { catalogCodingRoot: '/coding', catalogAiRoot: 'relative' },
    { catalogCodingRoot: '/coding\0', catalogAiRoot: '/ai' }
  ]) assert.throws(() => nativeCatalogArguments(config), /paired absolute paths/)
})

test('explicit public metadata configuration requires both roots without stat or root inference', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-catalog-'))
  try {
    await mkdir(join(root, 'native/gpui'), { recursive: true })
    const path = join(root, 'native/gpui/dev-runtime.local.json')
    assert.deepEqual(nativeRuntimeConfig(root), {})
    const config = { catalogCodingRoot: '/not-present/coding/./root', catalogAiRoot: '/not-present/ai' }
    await writeFile(path, JSON.stringify(config))
    assert.deepEqual(nativeRuntimeConfig(root), config)
    assert.equal(nativeBuildRuntime(root, {}).env.catalogCodingRoot, undefined)
    await writeFile(path, JSON.stringify({ backgroundImage: '/image', backgroundVideo: '/video' }))
    assert.throws(() => nativeRuntimeConfig(root), /mutually exclusive/)
    await writeFile(path, JSON.stringify({ catalogCodingRoot: '/coding' }))
    assert.throws(() => nativeRuntimeConfig(root), /must be paired/)
    await writeFile(path, JSON.stringify({ ...config, sdkAgentDir: '/auth' }))
    assert.throws(() => nativeRuntimeConfig(root), /Invalid native/)
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('loads explicit local caches, preserves environment overrides and disables downloads', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-runtime-'))
  try {
    await mkdir(join(root, 'native/gpui'), { recursive: true })
    const cargo = join(root, 'cargo')
    const rustup = join(root, 'rustup')
    const override = join(root, 'override')
    await mkdir(join(cargo, 'bin'), { recursive: true })
    await mkdir(rustup)
    await mkdir(override)
    await writeFile(join(cargo, 'bin/cargo'), 'fixture')
    const config = join(root, 'native/gpui/dev-runtime.local.json')
    await writeFile(config, JSON.stringify({ CARGO_HOME: cargo, RUSTUP_HOME: rustup, CARGO_TARGET_DIR: join(root, 'target') }))
    const build = nativeBuildRuntime(root, {})
    assert.equal(build.cargo, join(cargo, 'bin/cargo'))
    assert.equal(build.target, join(root, 'target'))
    assert.equal(build.env.RUSTUP_AUTO_INSTALL, '0')
    assert.equal(build.env.CARGO_NET_OFFLINE, 'true')
    assert.equal(nativeBuildRuntime(root, { CARGO_HOME: override }).env.CARGO_HOME, override)
    await writeFile(config, '{broken')
    assert.throws(() => nativeBuildRuntime(root, {}), /Invalid native/)
    await writeFile(config, JSON.stringify({ CARGO_HOME: 'relative' }))
    assert.throws(() => nativeBuildRuntime(root, {}), /absolute path/)
    await writeFile(config, JSON.stringify({ NODE_OPTIONS: '--import anything' }))
    assert.throws(() => nativeBuildRuntime(root, {}), /Invalid native/)
  } finally { await rm(root, { recursive: true, force: true }) }
})
