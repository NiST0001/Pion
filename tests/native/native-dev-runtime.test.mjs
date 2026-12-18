import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { nativeBuildRuntime, nativeCatalogArguments, nativeRuntimeConfig, nativeWorkspaceArguments, nativeWindowEnvironment } from '../../scripts/native-dev-runtime.mjs'

test('confirmed profile migration copies the old tree once and retains the replaced profile', async t => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-migrate-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  const userData = join(root, 'oneiron'), old = join(root, 'pion')
  const start = () => nativeWindowEnvironment({ mode: 'interactive' }, { userData }).PION_NATIVE_PROFILE_MIGRATION
  const override = process.env.PION_USER_DATA_DIR
  t.after(() => {
    if (override === undefined) delete process.env.PION_USER_DATA_DIR
    else process.env.PION_USER_DATA_DIR = override
  })
  delete process.env.PION_USER_DATA_DIR
  await mkdir(userData)
  await writeFile(join(userData, 'existing'), 'keep')
  assert.equal(start(), 'missing')
  await mkdir(join(old, 'native-drafts'), { recursive: true })
  await writeFile(join(old, 'native-drafts', 'draft'), 'old')
  assert.equal(start(), 'ready')
  assert.deepEqual(await readdir(userData), ['existing'])
  await writeFile(join(userData, '.migrate-pion.json'), JSON.stringify({ confirmed: true }))
  process.env.PION_USER_DATA_DIR = userData
  assert.equal(start(), undefined)
  delete process.env.PION_USER_DATA_DIR
  const result = start()
  assert.match(result, /^done:/)
  assert.equal(await readFile(join(result.slice(5), 'existing'), 'utf8'), 'keep')
  assert.equal(await readFile(join(userData, 'native-drafts', 'draft'), 'utf8'), 'old')
  await writeFile(join(userData, 'native-drafts', 'draft'), 'new')
  assert.equal(start(), 'ready')
  assert.equal(await readFile(join(old, 'native-drafts', 'draft'), 'utf8'), 'old')
  assert.equal(await readFile(join(userData, 'native-drafts', 'draft'), 'utf8'), 'new')
})

const workspaceArgs = [
  '--read-only-entry', '/artifacts with spaces/agent-sidecar.mjs',
  '--read-only-user-data', '/isolated/./profile',
  '--read-only-sdk-agent-dir', '/isolated/sdk',
  '--read-only-runtime-entry', '/artifacts with spaces/agent-runtime.mjs'
]

test('complete explicit paths select read-only; interactive forwards the opt-in and system helpers', () => {
  const config = { nodePtyRoot: '/helpers/pty', notificationExecutable: '/helpers/notify', uiPreferences: '/local/ui.json' }
  const uiArgs = ['--ui-preferences', '/local/ui.json']
  const binary = '/local build/pion-native-dev'
  assert.deepEqual(nativeWorkspaceArguments(['--binary', binary], config), {
    mode: 'diagnostics', binary, probe: false, argv: uiArgs
  })
  assert.deepEqual(nativeWorkspaceArguments(workspaceArgs, config), {
    mode: 'read-only', binary: undefined, probe: false, argv: [...workspaceArgs, ...uiArgs]
  })
  const cwd = ['--read-only-cwd', '/work/../fixture']
  assert.deepEqual(nativeWorkspaceArguments(['--interactive', ...workspaceArgs, ...cwd, '--binary', binary], config), {
    mode: 'interactive', binary, probe: false,
    argv: ['--interactive', ...workspaceArgs, ...cwd, ...uiArgs, '--node-pty-root', '/helpers/pty', '--notification-executable', '/helpers/notify']
  })
  assert.deepEqual(nativeWorkspaceArguments(['--probe-only', '--binary', binary], config), {
    mode: 'probe', binary, probe: true, argv: ['--probe-only']
  })
})

test('no business roots or artifacts are inferred; invalid opt-ins fail closed', () => {
  for (const args of [['--interactive'], ['--read-only-cwd', '/work'], workspaceArgs.slice(0, -2)]) {
    assert.throws(() => nativeWorkspaceArguments(args), /missing .*--read-only-runtime-entry/)
  }
  assert.throws(() => nativeWorkspaceArguments(['--probe-only', ...workspaceArgs]), /excludes business paths/)
  assert.throws(() => nativeWorkspaceArguments(['--probe-only', '--interactive']), /excludes business paths/)
  assert.throws(() => nativeWorkspaceArguments([...workspaceArgs, ...workspaceArgs.slice(0, 2)]), /duplicate/)
  for (const cwd of ['relative', '/work\0']) {
    assert.throws(() => nativeWorkspaceArguments([...workspaceArgs, '--read-only-cwd', cwd]), /absolute path/)
  }
})

test('regular Linux Oneiron and actual Pi SDK paths resolve without initializing state', async () => {
  const home = await mkdtemp(join(tmpdir(), 'pion-directory-fixture-'))
  try {
    const runtime = new URL('../../scripts/native-dev-runtime.mjs', import.meta.url).href
    const sdk = new URL('../../node_modules/@earendil-works/pi-coding-agent/dist/config.js', import.meta.url).href
    const command = `import { nativePionDirectories } from ${JSON.stringify(runtime)}
import { getAgentDir } from ${JSON.stringify(sdk)}
console.log(JSON.stringify(nativePionDirectories(getAgentDir)))`
    const directories = (env = {}) => JSON.parse(execFileSync(process.execPath, ['--input-type=module', '-e', command], {
      cwd: home, env: { HOME: home, ...env }, encoding: 'utf8'
    }))
    const defaults = { userData: join(home, '.config/oneiron'), sdkAgentDir: join(home, '.pi/agent') }
    assert.deepEqual(directories(), defaults)
    assert.deepEqual(directories({ XDG_DATA_HOME: '/installer-only', XDG_CONFIG_HOME: 'relative', PION_USER_DATA_DIR: '  ' }), defaults)
    assert.deepEqual(directories({ XDG_CONFIG_HOME: join(home, 'custom config'), PI_CODING_AGENT_DIR: '~/.pion/agent' }), {
      userData: join(home, 'custom config/oneiron'), sdkAgentDir: join(home, '.pion/agent')
    })
    assert.deepEqual(directories({ XDG_CONFIG_HOME: '/unused', PION_USER_DATA_DIR: ' override ', PI_CODING_AGENT_DIR: pathToFileURL(join(home, 'my agent')).href }), {
      userData: join(home, 'override'), sdkAgentDir: join(home, 'my agent')
    })
    assert.deepEqual(await readdir(home), [])
    await mkdir(defaults.userData, { recursive: true })
    await symlink(join(home, 'does not exist'), join(defaults.userData, '.pion-profile-writer.lock'))
    assert.deepEqual(directories(), defaults)
    assert.deepEqual(await readdir(defaults.userData), ['.pion-profile-writer.lock'])
  } finally { await rm(home, { recursive: true, force: true }) }
})

test('UI preferences use explicit absolute paths and stay outside probe', () => {
  const config = { uiPreferences: '/local/ui.json' }
  assert.deepEqual(nativeWorkspaceArguments([], config).argv, ['--ui-preferences', '/local/ui.json'])
  assert.deepEqual(nativeWorkspaceArguments(['--ui-preferences', '/override.json'], config).argv, ['--ui-preferences', '/override.json'])
  assert.deepEqual(nativeWorkspaceArguments(['--probe-only'], config).argv, ['--probe-only'])
  assert.throws(() => nativeWorkspaceArguments(['--probe-only', '--ui-preferences', '/ui.json']))
  assert.throws(() => nativeWorkspaceArguments([], { uiPreferences: 'relative' }))
  assert.throws(() => nativeWorkspaceArguments(['--ui-preferences', '/a', '--ui-preferences', '/b']))
})

test('dots default ignores preserved local wallpaper; media mode opts in and probe excludes sources', () => {
  const config = { backgroundImage: '/local images/preview.png' }
  assert.deepEqual(nativeWorkspaceArguments([], config).argv, [])
  assert.deepEqual(nativeWorkspaceArguments(['--background-mode', 'media'], config).argv,
    ['--background-mode', 'media', '--background-image', config.backgroundImage])
  assert.deepEqual(config, { backgroundImage: '/local images/preview.png' })
  assert.deepEqual(nativeWorkspaceArguments(['--background-image', '/override.png'], config).argv, ['--background-image', '/override.png'])
  assert.deepEqual(nativeWorkspaceArguments(['--probe-only'], config).argv, ['--probe-only'])
  assert.throws(() => nativeWorkspaceArguments(['--probe-only', '--background-image', '/image.png']), /excludes background/)
  assert.throws(() => nativeWorkspaceArguments(['--background-mode', 'media'], { backgroundImage: 'relative.png' }), /absolute/)
  assert.throws(() => nativeWorkspaceArguments(['--background-image', '/a.png', '--background-image', '/b.png']), /duplicate/)
  assert.equal(nativeBuildRuntime('/unused', {}, config).env.backgroundImage, undefined)
})

test('background mode accepts dots or media exactly once and rejects the retired scene mode', () => {
  const config = { backgroundVideo: '/old/video.mp4', ffmpegPath: '/ffmpeg', ffprobePath: '/ffprobe' }
  const dots = ['--background-mode', 'dots']
  assert.deepEqual(nativeWorkspaceArguments([], config).argv, [])
  assert.deepEqual(nativeWorkspaceArguments(dots, config).argv, dots)
  for (const flag of ['--background-image', '--background-video', '--ffmpeg', '--ffprobe']) {
    assert.throws(() => nativeWorkspaceArguments([...dots, flag, '/local/path'], config), /require media mode/)
  }
  assert.deepEqual(nativeWorkspaceArguments(['--background-mode', 'media'], config).argv,
    ['--background-mode', 'media', '--background-video', config.backgroundVideo, '--ffmpeg', config.ffmpegPath, '--ffprobe', config.ffprobePath])
  assert.deepEqual(nativeWorkspaceArguments(['--probe-only', ...dots], config).argv, ['--probe-only'])
  for (const args of [['--background-mode'], ['--background-mode', 'unknown'], ['--background-mode', 'scene'], ['--probe-only', '--background-mode', 'scene']]) {
    assert.throws(() => nativeWorkspaceArguments(args, config), /background-mode requires dots or media/)
  }
  assert.throws(() => nativeWorkspaceArguments([...dots, '--background-mode', 'media'], config), /duplicate/)
})

test('media requires a background image or video except in probe', () => {
  const media = ['--background-mode', 'media']
  const helpers = { ffmpegPath: '/ffmpeg', ffprobePath: '/ffprobe' }
  for (const config of [{}, helpers]) {
    assert.throws(() => nativeWorkspaceArguments(media, config), /requires an explicit background image or video/)
    assert.deepEqual(nativeWorkspaceArguments(['--probe-only', ...media], config).argv, ['--probe-only'])
  }
  assert.deepEqual(nativeWorkspaceArguments(['--probe-only', ...media], { backgroundImage: '/image.png' }).argv, ['--probe-only'])
  assert.throws(() => nativeWorkspaceArguments(['--probe-only', ...media, '--ffmpeg', helpers.ffmpegPath]), /excludes background/)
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
