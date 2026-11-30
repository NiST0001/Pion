import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { chmod, copyFile, lstat, mkdir, mkdtemp, readFile, readdir, readlink, realpath, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

const exec = promisify(execFile)
const source = fileURLToPath(new URL('../../dev.sh', import.meta.url))
async function executable(path, content) { await writeFile(path, content); await chmod(path, 0o700) }
async function nativeTree(root) {
  await mkdir(join(root, 'native/gpui'), { recursive: true })
  await writeFile(join(root, 'native/gpui/Cargo.toml'), '# fixture\n')
  await mkdir(join(root, 'scripts'), { recursive: true })
  await writeFile(join(root, 'scripts/dev-native.mjs'), '// fixture only\n')
}
async function fixture(entry = source) {
  const root = await mkdtemp(join(tmpdir(), 'pion-dev-launcher-'))
  await copyFile(entry, join(root, 'dev.sh'))
  await mkdir(join(root, 'bin'))
  const record = join(root, 'args')
  await executable(join(root, 'bin/node'), '#!/bin/sh\nprintf "%s\\n" "$PWD" "$@" > "$PION_FIXTURE_RECORD"\n')
  return { root, record, env: { PATH: `${root}/bin:/usr/bin:/bin`, HOME: root, PION_FIXTURE_RECORD: record } }
}

test('dev.sh auto-selects the native layout before Electron installation and preserves argument spaces', async () => {
  const { root, record, env } = await fixture()
  try {
    await nativeTree(root)
    await exec('/bin/bash', [join(root, 'dev.sh'), '--binary', '/fixture/path with spaces/native', '--probe-only'], { env })
    assert.deepEqual((await readFile(record, 'utf8')).trimEnd().split('\n'), [
      root, 'scripts/dev-native.mjs', '--binary', '/fixture/path with spaces/native', '--probe-only'
    ])
    await exec('/bin/bash', [join(root, 'dev.sh')], { env })
    assert.deepEqual((await readFile(record, 'utf8')).trimEnd().split('\n'), [root, 'scripts/dev-native.mjs'])
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh'), '--x11'], { env }), /Electron/)
    await rm(join(root, 'scripts/dev-native.mjs'))
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh')], { env }), /所选工作树尚无原生/)
    await rm(join(root, 'native'), { recursive: true })
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh'), '--binary', '/fixture/native'], { env }), /原生工作树/)
  } finally { await rm(root, { recursive: true, force: true }) }
})

const electronVitePath = 'node_modules/electron-vite/dist/index.js'
const vitePath = 'node_modules/vite/dist/node/index.js'
const sdkPath = 'node_modules/@earendil-works/pi-coding-agent'
const patchScript = fileURLToPath(new URL('../../scripts/apply-sdk-patches.mjs', import.meta.url))
const stagePrefix = '.pion-native-build-'
const nodeEntries = ['agent-sidecar.mjs', 'agent-runtime.mjs', 'policy-client.mjs']

async function recordingLauncher(root, home = root, { appExit = 0, sdkPatchError, externalOpener, cargoMode, overrides, actualSdkConfig = false } = {}) {
  await nativeTree(root)
  for (const name of ['dev-native.mjs', 'native-dev-runtime.mjs']) {
    await copyFile(fileURLToPath(new URL(`../../scripts/${name}`, import.meta.url)), join(root, 'scripts', name))
  }
  await mkdir(join(root, sdkPath, 'dist/modes/rpc'), { recursive: true })
  for (const name of ['dist/modes/rpc/rpc-client.js', 'dist/modes/rpc/rpc-client.d.ts']) {
    await writeFile(join(root, sdkPath, name), '{}')
  }
  await writeFile(join(root, sdkPath, 'package.json'), '{"type":"module"}')
  const installedSdkConfig = new URL(`../../${sdkPath}/dist/config.js`, import.meta.url).href
  await writeFile(join(root, sdkPath, 'dist/config.js'), actualSdkConfig
    ? `export { getAgentDir } from ${JSON.stringify(installedSdkConfig)}`
    : `import { join } from 'node:path'
export const getAgentDir = () => process.env.PI_CODING_AGENT_DIR || join(process.env.HOME, '.pi', 'agent')
`)
  await writeFile(join(root, 'scripts/apply-sdk-patches.mjs'), `
export async function checkSdkPatch(path) {
  if (path !== ${JSON.stringify(join(await realpath(root), sdkPath))}) throw new Error('wrong SDK directory: ' + path)
  const code = ${JSON.stringify(sdkPatchError)}
  if (code) throw Object.assign(new Error('fixture SDK check failed'), { code })
}
`)
  const record = join(root, 'args')
  const binary = join(root, 'native-fixture')
  const cwdRecord = join(root, 'app-cwd')
  const envRecord = join(root, 'app-env')
  const inheritedRecord = join(root, 'app-inherited-env')
  await executable(binary, `#!/bin/sh
pwd -P > '${cwdRecord}'
printf '%s\\n' "\${HOME-}" "\${XDG_CONFIG_HOME-}" "\${XDG_DATA_HOME-}" "\${XDG_CACHE_HOME-}" > '${envRecord}'
printf '%s\\n' "\${OPENAI_API_KEY+x}" "\${CUSTOM_PROVIDER_TOKEN+x}" "\${HTTPS_PROXY+x}" "\${http_proxy+x}" "\${WAYLAND_DISPLAY+x}" "\${DISPLAY+x}" "\${DBUS_SESSION_BUS_ADDRESS+x}" > '${inheritedRecord}'
printf '%s\\n' "$@" > '${record}'
for arg in "$@"; do
  case "$arg" in
    */out/${stagePrefix}*/main/agent-sidecar.mjs)
      for name in ${nodeEntries.join(' ')}; do
        [ -f "\${arg%/*}/$name" ] || exit 88
      done ;;
  esac
done
if [ ${appExit} -ne 0 ]; then echo 'fixture app failed' >&2; fi
exit ${appExit}
`)
  const cargoHome = join(root, 'cargo-cache')
  const cargoRecord = join(root, 'cargo-args')
  const target = join(root, 'cargo-target')
  await mkdir(join(cargoHome, 'bin'), { recursive: true })
  await mkdir(join(target, 'debug'), { recursive: true })
  const artifact = JSON.stringify({ reason: 'compiler-artifact', manifest_path: join(root, 'native/gpui/Cargo.toml'),
    target: { name: 'pion-native-dev', kind: ['bin'] }, executable: join(target, 'debug/pion-native-dev'), fresh: true })
  await executable(join(cargoHome, 'bin/cargo'), `#!/bin/sh
printf '%s\\n' "$@" >> '${cargoRecord}'
[ "$CARGO_NET_OFFLINE" = true ] && [ "$RUSTUP_AUTO_INSTALL" = 0 ] || exit 98
${cargoMode === 'fail-after-node-starts' ? `
for attempt in $(seq 100); do
  [ ! -f '${join(root, 'backend-ready')}' ] || exit 23
  sleep 0.05
done
exit 97` : cargoMode === 'missing-artifact' ? '' : `printf '%s\\n' '${artifact}'`}
printf '%s\\n' '{"reason":"build-finished","success":true}'
`)
  await copyFile(binary, join(target, 'debug/pion-native-dev'))
  const launcher = join(root, 'scripts/dev-native.mjs')
  const env = {
    HOME: home, PATH: `${cargoHome}/bin:/usr/bin:/bin`, CARGO_HOME: cargoHome, CARGO_TARGET_DIR: target,
    ...(externalOpener === undefined ? {} : { PION_NATIVE_EXTERNAL_OPENER: externalOpener }),
    ...overrides
  }
  const launchWithCargo = (...args) => exec(process.execPath, [launcher, ...args], { env })
  const launch = (...args) => launchWithCargo('--binary', binary, ...args)
  const recorded = async () => (await readFile(record, 'utf8')).trimEnd().split('\n').slice(4)
  return { launch, launchWithCargo, record, recorded, cargoRecord, cwdRecord, envRecord, inheritedRecord, env }
}

async function stubBundler(root, { exitCode = 0, entries = nodeEntries, waitForStop = false, profileMarker } = {}) {
  const buildRecord = join(root, 'node-builds.jsonl')
  const electronVite = join(root, electronVitePath), vite = join(root, vitePath)
  await mkdir(dirname(electronVite), { recursive: true })
  await mkdir(dirname(vite), { recursive: true })
  for (const module of ['electron-vite', 'vite']) {
    await writeFile(join(root, 'node_modules', module, 'package.json'), '{"type":"module"}')
  }
  await writeFile(electronVite, `import { dirname, join } from 'node:path'
export async function resolveConfig(options, command, mode) {
  const cwd = process.cwd(), stage = options.build.outDir
  if (command !== 'build' || mode !== 'production' || process.env.NODE_ENV_ELECTRON_VITE !== 'production' ||
      options.root !== stage || options.configFile !== join(cwd, 'electron.vite.config.ts') ||
      options.cacheDir !== join(stage, '.vite-cache') || dirname(stage) !== join(cwd, 'out')) throw new Error('bad Node build config')
  const input = Object.fromEntries([...${JSON.stringify(nodeEntries)}.map(name => name.slice(0, -4)), 'index', 'profile-sidecar'].map(name => [name, 'src/' + name + '.ts']))
  return { config: { main: { build: { outDir: join(stage, 'main'), rollupOptions: { input } } }, preload: {}, renderer: {} } }
}
`)
  await writeFile(vite, `import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
export async function build(config) {
  const main = config.build.outDir, stage = dirname(main), cwd = process.cwd()
  const inputs = Object.keys(config.build.rollupOptions.input)
  if (config.build.watch !== null || process.env.npm_config_offline !== 'true' ||
      JSON.stringify(inputs.map(name => name + '.mjs')) !== ${JSON.stringify(JSON.stringify(nodeEntries))}) throw new Error('bad Node build inputs')
  appendFileSync(${JSON.stringify(buildRecord)}, JSON.stringify({ cwd, stage }) + '\\n')
  mkdirSync(main, { recursive: true })
  for (const name of ${JSON.stringify(entries)}) writeFileSync(join(main, name), '// fresh fixture\\n')
  ${profileMarker === undefined ? '' : `writeFileSync(${JSON.stringify(profileMarker)}, 'fixture marker\\n', { flag: 'wx' })`}
  if (${waitForStop}) {
    const timer = setInterval(() => {}, 100)
    process.on('SIGTERM', () => {
      writeFileSync(join(cwd, 'backend-stopped'), '')
      clearInterval(timer)
      process.exit(45)
    })
    writeFileSync(join(cwd, 'backend-ready'), '')
    await new Promise(() => {})
  }
  if (${exitCode}) throw new Error('fixture Node build failed')
}
`)
  return buildRecord
}

async function stagedBuilds(root, buildRecord) {
  const calls = (await readFile(buildRecord, 'utf8')).trimEnd().split('\n').map(line => JSON.parse(line))
  const physicalRoot = await realpath(root)
  return calls.map(({ cwd, stage }) => {
    assert.equal(cwd, physicalRoot)
    assert.equal(dirname(stage), join(physicalRoot, 'out'))
    assert.match(basename(stage), /^\.pion-native-build-.+$/)
    return stage
  })
}

const workspace = (entry, profile, sdk, runtime) => [
  '--read-only-entry', entry, '--read-only-user-data', profile,
  '--read-only-sdk-agent-dir', sdk, '--read-only-runtime-entry', runtime
]

test('default launches stage fresh Node outputs and use the same Pion and SDK roots in both checkouts', async () => {
  const fixtureRoot = await mkdtemp(join(tmpdir(), 'pion-native-default-'))
  try {
    const home = await realpath(fixtureRoot)
    for (const checkout of ['worktree A', 'worktree B']) {
      const root = join(home, checkout)
      const { launch, launchWithCargo, recorded, cargoRecord } = await recordingLauncher(root, home)
      const buildRecord = await stubBundler(root)
      const profile = join(home, '.config/pion'), sdk = join(home, '.pi/agent')
      const expected = stage => ['--interactive', ...workspace(
        join(stage, 'main/agent-sidecar.mjs'), profile, sdk, join(stage, 'main/agent-runtime.mjs')
      ), '--ui-preferences', join(root, 'native/gpui/ui-preferences.local.json')]

      await launch()
      const first = await stagedBuilds(root, buildRecord)
      assert.equal(first.length, 1)
      assert.deepEqual(await recorded(), expected(first[0]))
      await assert.rejects(lstat(first[0]), { code: 'ENOENT' })
      await assert.rejects(lstat(cargoRecord), { code: 'ENOENT' })
      await assert.rejects(lstat(join(home, '.pion-native-dev')), { code: 'ENOENT' })
      for (const dir of [profile, sdk]) {
        if (checkout === 'worktree A') {
          await assert.rejects(lstat(dir), { code: 'ENOENT' })
          await mkdir(dir, { recursive: true })
          await chmod(dir, 0o755)
          await writeFile(join(dir, 'existing'), 'keep me\n')
        }
        assert.equal((await lstat(dir)).mode & 0o777, 0o755)
        assert.deepEqual(await readdir(dir), ['existing'])
      }

      const second = await launchWithCargo()
      assert.match(second.stderr, /Cargo: ready \(incremental cache hit\)/)
      const stages = await stagedBuilds(root, buildRecord)
      assert.equal(stages.length, 2)
      assert.notEqual(stages[1], stages[0])
      assert.deepEqual(await recorded(), expected(stages[1]))
      await assert.rejects(lstat(stages[1]), { code: 'ENOENT' })
      assert.match(await readFile(cargoRecord, 'utf8'), /^build\n/)
      for (const dir of [profile, sdk]) assert.equal(await readFile(join(dir, 'existing'), 'utf8'), 'keep me\n')
    }
  } finally { await rm(fixtureRoot, { recursive: true, force: true }) }
})

test('default launch requires local Node build dependencies even with stale out/main entries', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-missing-cli-'))
  try {
    const { launch, record } = await recordingLauncher(root)
    const staleMain = join(root, 'out/main')
    await mkdir(staleMain, { recursive: true })
    for (const name of nodeEntries) await writeFile(join(staleMain, name), '// stale fixture\n')
    await assert.rejects(launch(), error => {
      assert.ok(error.stderr.includes(electronVitePath), error.stderr)
      assert.match(error.stderr, /missing|not found|install|ENOENT/i)
      return true
    })
    await assert.rejects(lstat(record), { code: 'ENOENT' })
    assert.deepEqual(await readdir(join(root, 'out')), ['main'])
    for (const name of nodeEntries) assert.equal(await readFile(join(staleMain, name), 'utf8'), '// stale fixture\n')
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('default chat stops before Cargo, Node build and state setup when the SDK preflight fails', async () => {
  const fixtureRoot = await mkdtemp(join(tmpdir(), 'pion-native-sdk-'))
  try {
    const home = await realpath(fixtureRoot)
    for (const [name, sdkPatchError, message, recovery] of [
      ['pristine', 'SDK_PATCH_PRISTINE', /host patch required for chat is missing/, `node scripts/apply-sdk-patches.mjs --sdk-dir ${sdkPath}`],
      ['mixed', 'SDK_PATCH_MIXED', /host patch is incomplete/, 'npm ci --include=dev --ignore-scripts=false'],
      ['missing', undefined, /Local Pi SDK dependency missing/, 'npm ci --include=dev --ignore-scripts=false']
    ]) {
      const root = join(home, `worktree ${name}`)
      const { launchWithCargo, record, cargoRecord } = await recordingLauncher(root, home, { sdkPatchError })
      if (name === 'missing') {
        await copyFile(patchScript, join(root, 'scripts/apply-sdk-patches.mjs'))
        await rm(join(root, sdkPath), { recursive: true })
      }
      const buildRecord = await stubBundler(root)
      await assert.rejects(launchWithCargo(), error => {
        assert.equal(error.code, 1)
        assert.match(error.stderr, message)
        assert.ok(error.stderr.includes(`cd -- '${root}' && ${recovery}`), error.stderr)
        return true
      })
      for (const path of [record, cargoRecord, buildRecord, join(root, 'out'), join(home, '.pion-native-dev')]) {
        await assert.rejects(lstat(path), { code: 'ENOENT' })
      }
    }
  } finally { await rm(fixtureRoot, { recursive: true, force: true }) }
})

test('failed or incomplete Node builds remove the stage without spawning the app', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-build-failure-'))
  try {
    const { launch, record } = await recordingLauncher(root)
    const buildRecord = await stubBundler(root, { exitCode: 17 })
    await assert.rejects(launch(), /fixture Node build failed/)
    const [failedStage] = await stagedBuilds(root, buildRecord)
    await assert.rejects(lstat(failedStage), { code: 'ENOENT' })
    await assert.rejects(lstat(record), { code: 'ENOENT' })

    await stubBundler(root, { entries: nodeEntries.slice(0, 2) })
    await assert.rejects(launch(), /policy-client\.mjs/)
    const [, incompleteStage] = await stagedBuilds(root, buildRecord)
    await assert.rejects(lstat(incompleteStage), { code: 'ENOENT' })
    await assert.rejects(lstat(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('Cargo failure stops its concurrently running Node sibling before removing only the current stage', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-build-sibling-'))
  try {
    const { launchWithCargo, record } = await recordingLauncher(root, root, { cargoMode: 'fail-after-node-starts' })
    const buildRecord = await stubBundler(root, { waitForStop: true })
    const otherStage = join(root, 'out', `${stagePrefix}other`)
    await mkdir(otherStage, { recursive: true })
    await assert.rejects(launchWithCargo(), /Cargo: exited 23/)
    assert.equal(await readFile(join(root, 'backend-stopped'), 'utf8'), '')
    const [stage] = await stagedBuilds(root, buildRecord)
    await assert.rejects(lstat(stage), { code: 'ENOENT' })
    assert.ok((await lstat(otherStage)).isDirectory())
    await assert.rejects(lstat(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('Cargo success without an artifact receipt does not start an old binary', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-build-receipt-'))
  try {
    const { launchWithCargo, record } = await recordingLauncher(root, root, { cargoMode: 'missing-artifact' })
    await assert.rejects(launchWithCargo('--diagnostics'), /no unique current pion-native-dev executable reported/)
    await assert.rejects(lstat(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('a spawned app that exits unsuccessfully keeps its Node stage', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-app-failure-'))
  try {
    const { launch, recorded } = await recordingLauncher(root, root, { appExit: 23 })
    const buildRecord = await stubBundler(root)
    await assert.rejects(launch(), /fixture app failed/)
    const [stage] = await stagedBuilds(root, buildRecord)
    assert.ok((await recorded()).includes(join(stage, 'main/agent-sidecar.mjs')))
    for (const name of nodeEntries) {
      assert.equal(await readFile(join(stage, 'main', name), 'utf8'), '// fresh fixture\n')
    }
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('diagnostic, probe and explicit workspace modes bypass the SDK check, bundler and default state', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-bypass-'))
  try {
    const { launch, record, recorded } = await recordingLauncher(root)
    await writeFile(join(root, 'scripts/apply-sdk-patches.mjs'), 'throw new Error("unexpected SDK check")\n')
    const buildRecord = await stubBundler(root)
    const manual = workspace('/explicit paths/sidecar.mjs', '/isolated/profile', '/isolated/sdk', '/explicit/runtime.mjs')
    await assert.rejects(launch(...manual.slice(0, -2)), /missing --read-only-runtime-entry/)
    await assert.rejects(lstat(record), { code: 'ENOENT' })
    await launch(...manual)
    assert.deepEqual((await recorded()).slice(0, -2), manual)
    await launch('--interactive', ...manual)
    assert.deepEqual((await recorded()).slice(0, -2), ['--interactive', ...manual])
    await launch('--diagnostics')
    assert.deepEqual((await recorded()).slice(0, -2), [])
    await launch('--probe-only')
    assert.deepEqual(await recorded(), ['--probe-only'])
    await assert.rejects(lstat(buildRecord), { code: 'ENOENT' })
    await assert.rejects(lstat(join(root, '.pion-native-dev')), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('interactive launch inherits providers, proxies and desktop environment without extra flags', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-environment-'))
  try {
    const app = await recordingLauncher(root, root, { overrides: {
      OPENAI_API_KEY: 'fixture-only', CUSTOM_PROVIDER_TOKEN: 'fixture-only',
      HTTPS_PROXY: 'http://fixture.invalid', http_proxy: 'http://fixture.invalid',
      WAYLAND_DISPLAY: 'wayland-fixture', DISPLAY: ':42', DBUS_SESSION_BUS_ADDRESS: 'unix:path=/fixture/bus'
    } })
    await stubBundler(root)
    const manual = workspace('/explicit/sidecar.mjs', '/isolated/profile', '/isolated/sdk', '/explicit/runtime.mjs')
    for (const args of [[], ['--interactive', ...manual]]) {
      await app.launch(...args)
      assert.equal(await readFile(app.inheritedRecord, 'utf8'), 'x\nx\nx\nx\nx\nx\nx\n')
    }
    for (const args of [['--diagnostics'], ['--probe-only'], manual]) {
      await app.launch(...args)
      assert.equal(await readFile(app.inheritedRecord, 'utf8'), '\n\n\n\nx\n\n\n')
    }
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('native development forwards an explicit opener only for interactive workspaces', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-opener-'))
  try {
    // Deliberately absent: launching the workspace must neither probe nor run this path.
    const opener = `${root}/missing helper/./open`
    const { launch, recorded, record } = await recordingLauncher(root, root, { externalOpener: opener })
    await stubBundler(root)
    await launch()
    assert.deepEqual((await recorded()).slice(-2), ['--external-opener', opener])
    const manual = workspace('/explicit/sidecar.mjs', '/isolated/profile', '/isolated/sdk', '/explicit/runtime.mjs')
    for (const args of [manual, ['--diagnostics'], ['--probe-only']]) {
      await launch(...args)
      assert.equal((await recorded()).includes('--external-opener'), false)
    }
    await rm(record)
    const invalid = await recordingLauncher(root, root, { externalOpener: 'relative/opener' })
    await assert.rejects(invalid.launch('--interactive', ...manual), /PION_NATIVE_EXTERNAL_OPENER must be an absolute path/)
    await assert.rejects(lstat(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('default launch uses the regular roots and leaves markers present before or during the build untouched', async () => {
  const home = await mkdtemp(join(tmpdir(), 'pion-native-marker-'))
  try {
    for (const timing of ['before', 'during']) {
      const root = join(await realpath(home), timing)
      const profile = join(root, '.config/pion'), sdk = join(root, '.pi/agent')
      const marker = join(profile, '.pion-profile-writer.lock')
      const target = join(root, 'missing')
      const { launchWithCargo, recorded } = await recordingLauncher(root, root, {
        overrides: { PION_NATIVE_NEW_STATE: '1' }
      })
      await mkdir(profile, { recursive: true })
      if (timing === 'before') await symlink(target, marker)
      const build = await stubBundler(root, { profileMarker: timing === 'during' ? marker : undefined })

      await launchWithCargo()
      const [stage] = await stagedBuilds(root, build)
      assert.deepEqual(await recorded(), ['--interactive', ...workspace(
        join(stage, 'main/agent-sidecar.mjs'), profile, sdk, join(stage, 'main/agent-runtime.mjs')
      ), '--ui-preferences', join(root, 'native/gpui/ui-preferences.local.json')])
      if (timing === 'before') assert.equal(await readlink(marker), target)
      else assert.equal(await readFile(marker, 'utf8'), 'fixture marker\n')
      assert.deepEqual(await readdir(profile), ['.pion-profile-writer.lock'])
      for (const path of [join(root, '.pi'), join(root, '.pion-native-dev')]) {
        await assert.rejects(lstat(path), { code: 'ENOENT' })
      }
    }
  } finally { await rm(home, { recursive: true, force: true }) }
})

test('native launcher forwards explicit paired catalog paths without enabling business mode', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-catalog-launcher-'))
  try {
    const { launch, record, recorded } = await recordingLauncher(root)
    const config = join(root, 'native/gpui/dev-runtime.local.json')
    const roots = { catalogCodingRoot: '/public coding/./package', catalogAiRoot: '/public ai/root' }
    await writeFile(config, JSON.stringify(roots))
    await launch('--probe-only')
    const args = await recorded()
    assert.deepEqual(args, ['--catalog-coding-root', roots.catalogCodingRoot, '--catalog-ai-root', roots.catalogAiRoot, '--probe-only'])
    assert.equal(args.includes('--interactive'), false)
    assert.equal(args.includes('--read-only-entry'), false)
    await rm(record)
    await writeFile(config, JSON.stringify({ catalogCodingRoot: '/public/coding' }))
    await assert.rejects(launch(), /must be paired/)
    await assert.rejects(readFile(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('branch handoff from main to a checked-out GPUI worktree', async () => {
  const temp = await mkdtemp(join(tmpdir(), 'pion-branch-handoff-'))
  try {
    const home = await realpath(temp)
    const main = join(home, 'main checkout')
    const branch = 'feature/gpui-migration'
    const origin = process.env.PION_LEGACY_DEV_SCRIPT ?? source
    const expectFallback = process.env.PION_EXPECT_ELECTRON_FALLBACK === '1'
    const target = join(home, expectFallback ? 'GPUI checkout' : 'GPUI "quoted" checkout')
    const sourceBytes = await readFile(origin)
    await mkdir(main)
    await writeFile(join(main, 'dev.sh'), sourceBytes)
    await chmod(join(main, 'dev.sh'), 0o755)
    const gitEnv = { HOME: home, PATH: '/usr/bin:/bin', GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null' }
    const git = (cwd, ...args) => exec('git', ['-c', 'core.hooksPath=/dev/null', '-C', cwd, ...args], { env: gitEnv })
    const commit = cwd => git(cwd, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@invalid',
      'commit', '--quiet', '-m', 'fixture')
    await git(main, 'init', '--quiet', '-b', 'main')
    await git(main, 'add', 'dev.sh')
    await commit(main)
    const sourceHead = (await git(main, 'rev-parse', 'HEAD')).stdout
    await git(main, 'worktree', 'add', '--quiet', '-b', branch, target)
    const configHome = join(home, 'custom config')
    const dataHome = join(home, 'custom data')
    const cacheHome = join(home, 'custom cache')
    const sdk = join(home, '.pion/agent')
    const app = await recordingLauncher(target, home, { actualSdkConfig: true, overrides: {
      XDG_CONFIG_HOME: configHome, XDG_DATA_HOME: dataHome, XDG_CACHE_HOME: cacheHome,
      PI_CODING_AGENT_DIR: '~/.pion/agent', OPENAI_API_KEY: 'fixture-only', CUSTOM_PROVIDER_TOKEN: 'fixture-only'
    } })
    const build = await stubBundler(target)
    await copyFile(source, join(target, 'dev.sh'))
    await git(target, 'add', 'dev.sh', 'native/gpui/Cargo.toml', 'scripts/dev-native.mjs', 'scripts/native-dev-runtime.mjs')
    await commit(target)
    const targetHead = (await git(target, 'rev-parse', 'HEAD')).stdout
    const dirtyMain = Buffer.concat([sourceBytes, Buffer.from('\n# uncommitted main edit\n')])
    const targetBytes = Buffer.from((await readFile(source, 'utf8')).replace(
      '#!/usr/bin/env bash\n', '#!/usr/bin/env bash\necho "uncommitted target launcher"\n'
    ))
    await writeFile(join(main, 'dev.sh'), dirtyMain)
    await writeFile(join(target, 'dev.sh'), targetBytes)

    // Electron dependency checks can pass offline, but npm and the actual Electron binary must never run.
    const fallback = join(home, 'electron-command')
    const install = join(home, 'npm-command')
    const bin = join(app.env.CARGO_HOME, 'bin')
    await symlink(process.execPath, join(bin, 'node'))
    await executable(join(bin, 'npm'), `#!/bin/sh\nprintf '%s\\n' "$@" > '${install}'\nexit 91\n`)
    await executable(join(bin, 'npx'), `#!/bin/sh\nprintf '%s\\n' "$PWD" "$@" > '${fallback}'\nexit 90\n`)
    for (const name of ['electron-vite', 'react', 'vite']) {
      const module = join(target, 'node_modules', name)
      await mkdir(module, { recursive: true })
      await writeFile(join(module, 'index.js'), '')
    }
    await mkdir(join(target, 'node_modules/electron/dist'), { recursive: true })
    await executable(join(target, 'node_modules/electron/dist/electron'), '#!/bin/sh\nexit 92\n')

    const launch = (...args) => exec('./dev.sh', args, { cwd: main, env: { ...gitEnv, ...app.env }, timeout: 10000 })
    if (expectFallback) {
      await assert.rejects(launch('--branch', branch), error => {
        assert.equal(error.code, 90, 'only the Electron command stub exits with 90')
        assert.match(error.stdout, /已检出于 worktree:/)
        assert.match(error.stdout, /启动 electron-vite dev/)
        return true
      })
      assert.equal((await readFile(fallback, 'utf8')).trimEnd(), `${target}\nelectron-vite\ndev`)
      for (const path of [app.record, app.cwdRecord, app.cargoRecord, build, join(home, '.pion-native-dev')]) {
        await assert.rejects(lstat(path), { code: 'ENOENT' })
      }
    } else {
      const result = await launch('--branch', branch)
      assert.match(result.stdout, /已检出于 worktree:/)
      assert.match(result.stdout, /uncommitted target launcher/)
      await assert.rejects(lstat(fallback), { code: 'ENOENT' })
      assert.equal((await readFile(app.cwdRecord, 'utf8')).trimEnd(), target)
      assert.equal(await readFile(app.envRecord, 'utf8'), `${home}\n${configHome}\n${dataHome}\n${cacheHome}\n`)
      assert.deepEqual((await readFile(app.record, 'utf8')).split('\n').slice(0, 4), [
        '--node', process.execPath, '--sidecar', join(target, 'src/host/dev-sidecar.mjs')
      ])
      const [stage] = await stagedBuilds(target, build)
      // The process runs in the selected worktree; the app gets no project cwd override.
      assert.deepEqual(await app.recorded(), ['--interactive', ...workspace(
        join(stage, 'main/agent-sidecar.mjs'), join(configHome, 'pion'), sdk,
        join(stage, 'main/agent-runtime.mjs')
      ), '--ui-preferences', join(target, 'native/gpui/ui-preferences.local.json')])
      assert.equal(await readFile(app.cargoRecord, 'utf8'), `build\n--offline\n--locked\n--manifest-path\n${join(target, 'native/gpui/Cargo.toml')}\n--bin\npion-native-dev\n--message-format=json-render-diagnostics\n`)
      await assert.rejects(lstat(stage), { code: 'ENOENT' })
      for (const path of [configHome, dataHome, cacheHome, sdk]) {
        await assert.rejects(lstat(path), { code: 'ENOENT' })
      }

      const legacy = join(home, 'legacy "checkout"\nfolder')
      const legacyRecord = join(home, 'legacy-args')
      await git(main, 'worktree', 'add', '--quiet', '-b', 'legacy|electron', legacy)
      await writeFile(join(legacy, 'dev.sh'), `#!/usr/bin/env bash
printf '%s\\0' "$PWD" "$@" > "\${HOME}/legacy-args"
`)
      await launch('--debug-port', '9333', '--branch=legacy|electron', '--x11')
      assert.deepEqual((await readFile(legacyRecord, 'utf8')).split('\0'), [legacy, '--debug-port', '9333', '--x11', ''])
      const binary = join(home, 'binary "with spaces"')
      await launch('--binary', binary, '-b', 'legacy|electron', '--probe-only')
      assert.deepEqual((await readFile(legacyRecord, 'utf8')).split('\0'), [legacy, '--binary', binary, '--probe-only', ''])
      await git(main, 'branch', 'no-worktree')
      await assert.rejects(launch('--branch', 'no-worktree'), /没有唯一的已检出工作树/)
      await assert.rejects(launch('--branch', 'missing'), /本地分支不存在/)
      await assert.rejects(launch('--branch=', '--x11'), /需要分支名/)
      await assert.rejects(launch('--branch', branch, '-b', 'main'), /只能指定一次/)
      await assert.rejects(launch('--debug-port', '--branch', branch), /--debug-port 需要/)
      await assert.rejects(launch('--branch'), /非交互终端/)

      // A selected worktree without its launcher fails closed instead of falling through to Electron.
      await rm(join(target, 'dev.sh'))
      await assert.rejects(launch('--branch', branch), /目标工作树缺少 dev.sh/)
      await assert.rejects(lstat(fallback), { code: 'ENOENT' })
      await writeFile(join(target, 'dev.sh'), targetBytes, { mode: 0o755 })
    }
    await assert.rejects(lstat(install), { code: 'ENOENT' })
    assert.deepEqual(await readFile(join(main, 'dev.sh')), dirtyMain)
    assert.deepEqual(await readFile(join(target, 'dev.sh')), targetBytes)
    for (const [cwd, head, name] of [[main, sourceHead, 'main'], [target, targetHead, branch]]) {
      assert.equal((await git(cwd, 'rev-parse', 'HEAD')).stdout, head)
      assert.equal((await git(cwd, 'branch', '--show-current')).stdout.trim(), name)
      assert.equal((await git(cwd, 'status', '--porcelain', '--untracked-files=no')).stdout, ' M dev.sh\n')
    }
  } finally { await rm(temp, { recursive: true, force: true }) }
})
