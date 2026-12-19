import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { chmod, copyFile, lstat, mkdir, mkdtemp, readFile, readdir, readlink, realpath, rename, rm, symlink, writeFile } from 'node:fs/promises'
import { setTimeout as delay } from 'node:timers/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'

const exec = promisify(execFile)
const source = fileURLToPath(new URL('../../dev.sh', import.meta.url))
const copyScript = (root, name) => copyFile(new URL(`../../scripts/${name}`, import.meta.url), join(root, 'scripts', name))
const linuxTest = (name, run) => test(name, { skip: process.platform !== 'linux' && 'GPUI launcher fixtures require Linux' }, run)
const unavailableEntry = /尚无原生开发入口或入口不可用/
async function executable(path, content) { await writeFile(path, content); await chmod(path, 0o700) }
async function nativeTree(root) {
  await mkdir(join(root, 'native/gpui'), { recursive: true })
  await writeFile(join(root, 'package.json'), '{"version":"fixture"}')
  await writeFile(join(root, 'native/gpui/Cargo.toml'), '# fixture\n')
  await mkdir(join(root, 'scripts'), { recursive: true })
  await writeFile(join(root, 'scripts/dev-native.mjs'), '// fixture only\n')
}
async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'pion-dev-launcher-'))
  await copyFile(source, join(root, 'dev.sh'))
  await mkdir(join(root, 'bin'))
  const record = join(root, 'args')
  await executable(join(root, 'bin/node'), '#!/bin/sh\nprintf "%s\\n" "$PWD" "$NODE_ENV" "$@" > "$PION_FIXTURE_RECORD"\n')
  return { root, record, env: { PATH: `${root}/bin:/usr/bin:/bin`, HOME: root, PION_FIXTURE_RECORD: record } }
}

linuxTest('dev.sh defaults to GPUI and preserves argument spaces', async () => {
  const { root, record, env } = await fixture()
  try {
    await nativeTree(root)
    await exec('/bin/bash', [join(root, 'dev.sh'), '--binary', '/fixture/path with spaces/native', '--probe-only'], { env })
    assert.deepEqual((await readFile(record, 'utf8')).trimEnd().split('\n'), [
      root, 'development', 'scripts/dev-native.mjs', '--binary', '/fixture/path with spaces/native', '--probe-only'
    ])
    await copyScript(root, 'dev.mjs')
    for (const args of [[], ['--native']]) {
      await exec(process.execPath, [join(root, 'scripts/dev.mjs'), ...args], { env })
      assert.deepEqual((await readFile(record, 'utf8')).trimEnd().split('\n'), [root, 'development', 'scripts/dev-native.mjs'])
    }
    await rm(record)
    for (const args of [['--x11'], ['--debug-port', '9333'], ['--reset']]) {
      await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh'), ...args], { env }), /已移除 Electron 参数/)
    }
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh')], { env: { ...env, ELECTRON_ARGS: '--debug' } }), /已移除 ELECTRON_ARGS/)
    await rm(join(root, 'scripts/dev-native.mjs'))
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh')], { env }), { code: 1, stderr: unavailableEntry })
    await rm(join(root, 'native'), { recursive: true })
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh'), '--binary', '/fixture/native'], { env }), /尚无原生开发入口/)
    await assert.rejects(lstat(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

// Exercise the same Node-only dispatch on Unix CI as on Windows, without a product binary.
const portableEntry = ['--import', 'data:text/javascript,process.execve=undefined', 'scripts/dev.mjs']

test('npm portable entry selects only an existing native worktree and forwards public arguments', async t => {
  const home = await realpath(await mkdtemp(join(tmpdir(), 'oneiron-branch-')))
  t.after(() => rm(home, { recursive: true, force: true }))
  const root = join(home, 'main'), target = join(home, '开发 with spaces'), branch = 'feature/desktop'
  const env = { HOME: home, PATH: process.env.PATH, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: join(home, 'gitconfig'),
    ...(process.platform === 'win32' && { USERPROFILE: home, SystemRoot: process.env.SystemRoot }) }
  const git = (...args) => exec('git', ['-c', `core.hooksPath=${join(home, 'no-hooks')}`, ...args], { cwd: root, env })
  const launch = (...args) => exec(process.execPath, [...portableEntry, ...args], { cwd: root, env })
  await mkdir(join(root, 'scripts'), { recursive: true })
  await copyScript(root, 'dev.mjs')
  await git('init', '--quiet', '-b', 'main')
  await git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@invalid', 'commit', '--allow-empty', '-m', 'fixture')
  await git('worktree', 'add', '--quiet', '-b', branch, target)
  await git('branch', 'no-worktree')
  await assert.rejects(launch('--branch', branch), /尚无原生开发入口/)
  await nativeTree(target)
  await writeFile(join(target, 'scripts/dev-native.mjs'), `console.log(JSON.stringify([process.cwd(), process.env.NODE_ENV, ...process.argv.slice(2)]))`)
  const binary = join(home, '本机 exe', 'native.exe')
  for (const choice of [['-b', branch], [`--branch=${branch}`], ['--branch', branch]]) {
    const { stdout } = await launch('--native', '--binary', binary, ...choice, '--probe-only')
    assert.deepEqual(JSON.parse(stdout.trimEnd().split('\n').at(-1)), [target, 'development', '--binary', binary, '--probe-only'])
  }
  await assert.rejects(launch('--branch', 'no-worktree'), /没有唯一的已检出工作树/)
  await assert.rejects(launch('--branch', 'missing'), /本地分支不存在/)
  await assert.rejects(launch('--branch'), /非交互终端/)
  await assert.rejects(launch('--branch', branch, '-b', 'main'), /只能指定一次/)
  await assert.rejects(launch('--binary', 'relative'), /--binary 需要绝对路径/)
  await assert.rejects(launch('--x11'), /已移除 Electron 参数/)
  assert.equal((await git('branch', '--show-current')).stdout.trim(), 'main')
})

const vitePath = 'node_modules/vite/dist/node/index.js'
const sdkPath = 'node_modules/@earendil-works/pi-coding-agent'
const stagePrefix = '.oneiron-build-'
const devInputs = {
  'agent-sidecar': 'src/host/agent-sidecar.ts',
  'agent-runtime': 'src/main/agent-runtime.ts',
  'policy-client': 'src/host/policy-client.ts'
}
const releaseInputs = {
  ...devInputs,
  'profile-sidecar': 'src/host/profile-sidecar.ts',
  'diagnostic-sidecar': 'src/host/dev-sidecar.mjs',
  'data-migration': 'src/host/native-data-migration-entry.ts'
}
const entryFiles = inputs => Object.keys(inputs).map(name => `${name}.mjs`)
const nodeEntries = entryFiles(devInputs)
const sharedChunk = 'oneiron-chunk-fixture.mjs'
const freshNodeBytes = '// fresh fixture\n'

async function developmentTree(root, actualSdkConfig = false) {
  await nativeTree(root)
  for (const name of ['dev-native.mjs', 'native-dev-runtime.mjs', 'native-dev-cache.mjs']) await copyScript(root, name)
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
}

async function recordingLauncher(root, home = root, { appExit = 0, sdkPatchError, externalOpener, cargoMode, overrides, actualSdkConfig = false, runBackend = false } = {}) {
  await developmentTree(root, actualSdkConfig)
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
printf '%s\\n' "\${OPENAI_API_KEY+x}" "\${CUSTOM_PROVIDER_TOKEN+x}" "\${HTTPS_PROXY+x}" "\${http_proxy+x}" "\${WAYLAND_DISPLAY+x}" "\${DISPLAY+x}" "\${DBUS_SESSION_BUS_ADDRESS+x}" "\${PION_NATIVE_UI_LIGHTS-unset}" "\${PION_NATIVE_GLASS_REFLECTIONS-unset}" "\${PION_NATIVE_GLASS_QUALITY-unset}" > '${inheritedRecord}'
printf '%s\\n' "$@" > '${record}'
for arg in "$@"; do
  case "$arg" in
    */${stagePrefix}*/main/agent-sidecar.mjs)
      for name in ${[...nodeEntries, sharedChunk].join(' ')}; do
        [ -f "\${arg%/*}/$name" ] || exit 88
      done
      ${runBackend ? '"$2" "$arg" || exit 89' : ':'} ;;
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
    target: { name: 'oneiron', kind: ['bin'] }, executable: join(target, 'debug/oneiron'), fresh: true })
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
  await copyFile(binary, join(target, 'debug/oneiron'))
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

async function stubBundler(root, { production = false, exitCode = 0, waitForStop = false, releaseFile, profileMarker,
  policyExports = ['recordPermissionIntent', 'takePermissionIntent'], unexpectedImport, sharedImport, entries,
  esbuildOverride, guardModule, fallbackBase, buildParent, moduleCode = {} } = {}) {
  const inputs = production ? releaseInputs : devInputs
  const buildRecord = join(root, 'node-builds.jsonl')
  const vite = join(root, vitePath)
  await mkdir(dirname(vite), { recursive: true })
  await writeFile(join(root, 'node_modules/vite/package.json'), '{"type":"module"}')
  await writeFile(vite, `import assert from 'node:assert/strict'
import { appendFileSync, existsSync, lstatSync, realpathSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
export async function build(config) {
  const main = config.build.outDir, stage = dirname(main), cwd = realpathSync(process.cwd())
  const { input, external, preserveEntrySignatures, output } = config.build.rollupOptions
  assert.equal(config.root, cwd)
  assert.equal(config.mode, 'production')
  assert.equal(config.configFile, false)
  assert.equal(config.envFile, false)
  assert.equal(config.publicDir, false)
  assert.equal(config.cacheDir, join(stage, '.vite-cache'))
  assert.equal(main, join(stage, 'main'))
  const fallbackBase = ${JSON.stringify(fallbackBase)}
  if (fallbackBase) {
    assert.equal(dirname(dirname(stage)), fallbackBase)
    if (process.platform !== 'win32') for (const path of [stage, dirname(stage)]) {
      const info = lstatSync(path)
      assert.equal(info.mode & 0o777, 0o700)
      assert.equal(info.uid, process.geteuid())
    }
  } else assert.equal(dirname(stage), ${JSON.stringify(buildParent)} ?? join(cwd, 'out'))
  assert.equal(config.ssr.target, 'node')
  assert.equal(config.build.ssr, true)
  assert.equal(config.build.write, false)
  assert.equal(config.build.watch, null)
  assert.equal(process.env.NODE_ENV, 'production')
  assert.equal(process.env.npm_config_offline, 'true')
  if (!${production}) {
    assert.deepEqual(config.envPrefix, [])
    assert.equal(process.env.HOME, stage)
    assert.equal(process.env.TMPDIR, stage)
    if (process.platform === 'win32') {
      assert.equal(process.env.PATH, join(process.env.SystemRoot, 'System32'))
      for (const key of ['USERPROFILE', 'LOCALAPPDATA', 'APPDATA', 'TMP', 'TEMP']) assert.equal(process.env[key], stage)
    }
    for (const key of ['OPENAI_API_KEY', 'CUSTOM_PROVIDER_TOKEN', 'VITE_FAKE_SECRET']) {
      assert.equal(Object.hasOwn(process.env, key), false)
    }
    const esbuildOverride = ${JSON.stringify(esbuildOverride)}
    assert.equal(process.env.ESBUILD_BINARY_PATH, esbuildOverride && existsSync(esbuildOverride) ? esbuildOverride : undefined)
  }
  assert.deepEqual(input, Object.fromEntries(Object.entries(${JSON.stringify(inputs)})
    .map(([name, source]) => [name, join(cwd, source)])))
  assert.equal(preserveEntrySignatures, 'strict')
  assert.deepEqual(output, { format: 'es', entryFileNames: '[name].mjs', chunkFileNames: 'oneiron-chunk-[hash].mjs' })
  assert.equal(external('node:fs'), true)
  assert.equal(external('@earendil-works/pi-coding-agent'), true)
  assert.equal(external('electron'), false)
  appendFileSync(${JSON.stringify(buildRecord)}, JSON.stringify({ cwd, stage }) + '\\n')
  ${guardModule === undefined ? '' : `config.plugins?.find(plugin => plugin.name === 'oneiron-source')?.load.handler(realpathSync(join(cwd, ${JSON.stringify(guardModule)})))`}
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
  ${releaseFile === undefined ? '' : `
  writeFileSync(join(cwd, 'backend-ready'), '')
  const releaseFile = ${JSON.stringify(releaseFile)}
  while (!existsSync(releaseFile)) await new Promise(resolve => setTimeout(resolve, 10))`}
  if (${exitCode}) throw new Error('fixture Node build failed')
  const shared = ${JSON.stringify(sharedChunk)}
  const code = ${JSON.stringify(sharedImport ? '// rejected fixture\n' : freshNodeBytes)}
  const modules = ${JSON.stringify(moduleCode)}
  return { output: [
    { type: 'chunk', fileName: shared, isEntry: false, code: modules[shared] ?? code,
      imports: ${JSON.stringify(sharedImport ? [sharedImport] : [])}, dynamicImports: [], exports: [] },
    ...${JSON.stringify(entries ?? entryFiles(inputs))}.map(fileName => ({
      type: 'chunk', fileName, isEntry: true, code: modules[fileName] ?? code,
      imports: ['agent-sidecar.mjs', 'profile-sidecar.mjs'].includes(fileName) ? [shared] : [],
      dynamicImports: fileName === 'agent-sidecar.mjs' ? ${JSON.stringify(unexpectedImport ? [unexpectedImport] : [])} : [],
      exports: fileName === 'policy-client.mjs' ? ${JSON.stringify(policyExports)}
        : fileName === 'data-migration.mjs' ? ['createMigrationTool', 'createNativeDataMigration'] : []
    }))
  ] }
}
`)
  return buildRecord
}

async function stagedBuilds(root, buildRecord, fallbackBase) {
  const calls = (await readFile(buildRecord, 'utf8')).trimEnd().split('\n').map(line => JSON.parse(line))
  const physicalRoot = await realpath(root)
  return calls.map(({ cwd, stage }) => {
    assert.equal(cwd, physicalRoot)
    if (fallbackBase) assert.equal(dirname(dirname(stage)), fallbackBase)
    else assert.equal(dirname(stage), join(physicalRoot, 'out'))
    assert.match(basename(stage), /^\.oneiron-build-.+$/)
    return stage
  })
}

const workspace = (entry, profile, sdk, runtime) => [
  '--read-only-entry', entry, '--read-only-user-data', profile,
  '--read-only-sdk-agent-dir', sdk, '--read-only-runtime-entry', runtime
]

linuxTest('local GPUI install replaces only the active program, preserves version, and launches without the checkout', async () => {
  const base = await realpath(await mkdtemp(join(tmpdir(), 'oneiron-install-')))
  try {
    const root = join(base, 'checkout'), home = join(base, "home ' %d"), data = join(base, "data ' $folder")
    const versions = join(data, 'oneiron/versions'), launcher = join(home, '.local/bin/oneiron')
    const fixture = await recordingLauncher(root, home)
    for (const name of ['install-local.sh', 'install-local.mjs', 'launch-local.mjs', 'build-native.mjs']) await copyScript(root, name)
    const put = async (path, value) => {
      await mkdir(dirname(path), { recursive: true })
      await writeFile(path, value)
    }
    const version = value => JSON.stringify({ name: 'oneiron', productName: 'Oneiron', version: value, dependencies: {} })
    await put(join(root, 'package.json'), version('0.2.0'))
    await put(join(root, 'package-lock.json'), JSON.stringify({ packages: {
      [sdkPath]: { version: '1' }, 'node_modules/vite': { dev: true }, 'node_modules/absent': { optional: true },
      'node_modules/pg': { version: '1', dependencies: { 'pg-pool': '2' } }, 'node_modules/pg-pool': { version: '2' }
    } }))
    const bot = join(root, '.pion-worktrees/Pion-feature-bot')
    await put(join(bot, 'node_modules/pg/package.json'), '{"version":"1"}')
    await put(join(bot, 'node_modules/pg-pool/package.json'), '{"version":"2"}')
    const assets = 'runtime-assets/stage2'
    await put(join(bot, assets, 'postgres/bin/initdb'), 'initdb')
    await put(join(bot, assets, 'postgres/share/extension/vector.control'), 'vector')
    await put(join(bot, assets, 'hindsight-facts-v1-dev4/service/pion-hindsight.py'), 'memory')
    await put(join(bot, assets, 'hindsight-old/test'), 'skip')
    await put(join(root, sdkPath, 'package.json'), '{"type":"module","version":"1"}')
    for (const path of ['LICENSE', 'native/gpui/fonts/OFL.txt', 'native/licenses/notice', 'native/gpui/icons/lily.png']) {
      await put(join(root, path), path)
    }
    await put(join(home, '.config/pion/settings.json'), 'keep user settings')
    await put(join(data, 'pion/app/package.json'), 'keep legacy app')
    await put(join(data, 'applications/pion.desktop'), 'Name=Oneiron\n')
    await put(join(versions, 'unrelated/keep'), 'untouched')
    const env = { ...fixture.env, PATH: `${dirname(process.execPath)}:${fixture.env.PATH}`, XDG_DATA_HOME: data }
    const install = (...args) => exec('/bin/sh', [join(root, 'scripts/install-local.sh'), ...args], { cwd: base, env })
    const run = (...args) => exec(launcher, args, { cwd: base, env })
    const bundle = options => stubBundler(root, { production: true, buildParent: versions, ...options })
    await bundle()
    await install()
    assert.match(await readFile(fixture.cargoRecord, 'utf8'), /--release/)
    assert.equal(await readFile(join(root, 'package.json'), 'utf8'), version('0.2.0'))
    const first = join(versions, '0.2.0')
    const legacy = join(home, '.local/bin/pion')
    await assert.rejects(lstat(legacy), { code: 'ENOENT' })
    await put(legacy, await readFile(launcher, 'utf8'))
    await put(join(first, 'stale'), 'old program file')
    await install('--binary', join(root, 'native-fixture'))
    await assert.rejects(lstat(join(first, 'stale')), { code: 'ENOENT' })
    await assert.rejects(lstat(legacy), { code: 'ENOENT' })
    await put(legacy, 'unrelated command')
    await put(join(root, 'package.json'), version('0.2.1'))
    await bundle({ exitCode: 1 })
    await assert.rejects(install(), /fixture Node build failed/)
    assert.equal((await run('--version')).stdout.trim(), 'Oneiron 0.2.0')
    await bundle()
    await install()
    await rename(root, join(base, 'offline'))
    const current = join(versions, '0.2.1'), service = join(current, 'service')
    assert.deepEqual((await readdir(versions)).sort(), ['0.2.1', 'unrelated'])
    assert.deepEqual((await readdir(service)).sort(), [...entryFiles(releaseInputs), sharedChunk, 'node_modules'].sort())
    assert.deepEqual((await readdir(join(service, 'node_modules'))).sort(), ['@earendil-works', 'pg', 'pg-pool'])
    assert.deepEqual((await readdir(join(current, assets))).sort(), ['hindsight-facts-v1-dev4', 'postgres'])
    assert.equal(await readFile(join(current, assets, 'postgres/bin/initdb'), 'utf8'), 'initdb')
    assert.equal(await readFile(join(current, assets, 'postgres/share/extension/vector.control'), 'utf8'), 'vector')
    assert.equal((await run('--version')).stdout.trim(), 'Oneiron 0.2.1')
    await mkdir(root)
    await run('--probe-only')
    assert.deepEqual(await fixture.recorded(), ['--probe-only'])
    await run()
    assert.deepEqual(await fixture.recorded(), ['--interactive', '--read-only-entry', join(service, 'agent-sidecar.mjs'),
      '--read-only-user-data', join(home, '.config/oneiron'), '--read-only-sdk-agent-dir', join(home, '.pi/agent'),
      '--read-only-runtime-entry', join(service, 'agent-runtime.mjs'), '--ui-preferences', join(home, '.config/oneiron/ui-preferences.local.json')])
    assert.equal(await readFile(join(home, '.config/pion/settings.json'), 'utf8'), 'keep user settings')
    assert.equal(await readFile(join(data, 'pion/app/package.json'), 'utf8'), 'keep legacy app')
    assert.ok((await lstat(join(current, 'bin/oneiron'))).isFile())
    assert.equal(await readFile(legacy, 'utf8'), 'unrelated command')
    const menu = await readFile(join(data, 'applications/oneiron.desktop'), 'utf8')
    assert.match(menu, /Exec=\/usr\/bin\/env ".*%%d\/.local\/bin\/oneiron"/)
    assert.ok(menu.includes(`Icon=${join(current, 'lily.png')}`))
    assert.equal(await readFile(join(data, 'applications/pion.desktop'), 'utf8'), menu + 'NoDisplay=true\n')
    assert.equal(await readFile(join(current, 'lily.png'), 'utf8'), 'native/gpui/icons/lily.png')
    assert.equal(await readFile(join(data, 'applications/dev.pion.native.desktop'), 'utf8'), menu + 'NoDisplay=true\n')
  } finally { await rm(base, { recursive: true, force: true }) }
})

test('node-only build publishes six service entries and shared ESM without Cargo or replacing unrelated outputs', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'pion-native-node-only-')))
  try {
    await mkdir(join(root, 'scripts'))
    await writeFile(join(root, 'package.json'), '{"version":"fixture"}')
    for (const name of ['build-native.mjs', 'native-dev-runtime.mjs']) await copyScript(root, name)
    const build = () => exec(process.execPath, [join(root, 'scripts/build-native.mjs'), '--node-only'], {
      cwd: root, env: {
        PATH: root, CARGO_HOME: join(root, 'absent-cargo-cache'),
        ...(process.platform === 'win32' && process.env.SystemRoot ? { SystemRoot: process.env.SystemRoot } : {})
      }
    })
    const main = join(root, 'out/main')
    await mkdir(main, { recursive: true })
    const preserved = { 'pion-chunk-old.mjs': '// still used by an older service\n', 'keep.txt': 'untouched\n' }
    for (const [name, content] of Object.entries(preserved)) await writeFile(join(main, name), content)
    await writeFile(join(main, 'agent-sidecar.mjs'), '// stale fixture\n')

    const buildRecord = await stubBundler(root, { production: true })
    await build()
    const expected = { ...preserved, ...Object.fromEntries([...entryFiles(releaseInputs), sharedChunk].map(name => [name, freshNodeBytes])) }
    async function assertPublished() {
      assert.deepEqual((await readdir(main)).sort(), Object.keys(expected).sort())
      for (const [name, content] of Object.entries(expected)) assert.equal(await readFile(join(main, name), 'utf8'), content)
      assert.deepEqual(await readdir(join(root, 'out')), ['main'])
    }
    await assertPublished()

    await stubBundler(root, { production: true, sharedImport: 'node-pty' })
    await assert.rejects(build(), { code: 1, stderr: /profile-sidecar\.mjs must remain independent of node-pty/ })
    assert.equal((await stagedBuilds(root, buildRecord)).length, 2)
    await assertPublished()
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('desktop launcher uses the host profile and an isolated worker without a shell or symlink privileges', async t => {
  const home = await realpath(await mkdtemp(join(tmpdir(), 'oneiron-desktop-')))
  t.after(() => rm(home, { recursive: true, force: true }))
  const root = join(home, '工作树 with spaces'), temp = join(home, 'temp')
  await developmentTree(root)
  await copyScript(root, 'dev.mjs')
  await mkdir(temp)
  await writeFile(join(root, 'out'), 'use fallback')
  const build = await stubBundler(root, { fallbackBase: temp, moduleCode: {
    'agent-sidecar.mjs': `import '@earendil-works/pi-coding-agent/dist/config.js'`
  } })
  // Only replace the GPUI executable with a Node recorder. The Vite worker uses the real launcher path.
  const mock = join(home, 'record.mjs')
  await writeFile(mock, `import cp from 'node:child_process'
import { syncBuiltinESMExports } from 'node:module'
const spawn = cp.spawn
cp.spawn = (file, args, options) => spawn(file, args[0] === '--node' ? ['capture.mjs', ...args] : args, options)
syncBuiltinESMExports()`)
  await writeFile(join(root, 'capture.mjs'), `import { pathToFileURL } from 'node:url'
const argv = process.argv.slice(2)
if (argv.includes('--interactive')) await import(pathToFileURL(argv[argv.indexOf('--read-only-entry') + 1]))
console.log(JSON.stringify({ argv, mode: process.env.NODE_ENV, token: process.env.CUSTOM_PROVIDER_TOKEN, system: process.env.SystemRoot,
  temp: process.env.TMPDIR, path: process.env.PATH, display: process.env.WAYLAND_DISPLAY }))`)
  const windows = process.platform === 'win32'
  const env = { HOME: home, TMPDIR: temp, CUSTOM_PROVIDER_TOKEN: 'fixture', WAYLAND_DISPLAY: 'fixture',
    ...(windows ? { USERPROFILE: home, APPDATA: join(home, 'roaming'), TEMP: temp, TMP: temp, SystemRoot: process.env.SystemRoot, Path: home } : { PATH: home }) }
  const launch = async (...args) => JSON.parse((await exec(process.execPath, ['--import', pathToFileURL(mock).href,
    ...portableEntry, '--binary', process.execPath, ...args], { cwd: root, env })).stdout)
  const app = await launch()
  const [stage] = await stagedBuilds(root, build, temp)
  const config = windows ? 'roaming' : process.platform === 'darwin' ? 'Library/Application Support' : '.config'
  assert.deepEqual(app.argv.slice(4), ['--interactive', ...workspace(join(stage, 'main/agent-sidecar.mjs'),
    join(home, config, 'oneiron'), join(home, '.pi/agent'), join(stage, 'main/agent-runtime.mjs')),
    '--ui-preferences', join(root, 'native/gpui/ui-preferences.local.json')])
  assert.equal(app.mode, 'development')
  assert.equal(app.token, 'fixture')
  await assert.rejects(lstat(stage), { code: 'ENOENT' })
  const probe = await launch('--probe-only')
  assert.deepEqual(probe.argv.slice(4), ['--probe-only'])
  assert.equal(probe.path, home)
  assert.equal(probe.token, undefined)
  if (windows) assert.equal(probe.system, env.SystemRoot)
  if (process.platform === 'darwin') assert.equal(probe.temp, temp)
  assert.equal(probe.display, process.platform === 'linux' ? 'fixture' : undefined)
  assert.equal((await stagedBuilds(root, build, temp)).length, 1)
})

linuxTest('default launches warm reuse per checkout, with distinct stages and unchanged Oneiron and SDK roots', async () => {
  const fixtureRoot = await mkdtemp(join(tmpdir(), 'pion-native-default-'))
  try {
    const home = await realpath(fixtureRoot)
    for (const checkout of ['worktree A', 'worktree B']) {
      const root = join(home, checkout)
      const { launch, launchWithCargo, recorded, cargoRecord } = await recordingLauncher(root, home)
      const buildRecord = await stubBundler(root)
      const profile = join(home, '.config/oneiron'), sdk = join(home, '.pi/agent')
      const expected = stage => ['--interactive', ...workspace(
        join(stage, 'main/agent-sidecar.mjs'), profile, sdk, join(stage, 'main/agent-runtime.mjs')
      ), '--ui-preferences', join(root, 'native/gpui/ui-preferences.local.json')]

      const { stderr } = await launch()
      assert.match(stderr, /starting Oneiron development window/)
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
      assert.match(second.stderr, /Node backend: ready \(cache hit\)/)
      assert.equal(stages.length, 1)
      const warmStage = dirname(dirname((await recorded())[2]))
      assert.notEqual(warmStage, stages[0])
      assert.deepEqual(await recorded(), expected(warmStage))
      await assert.rejects(lstat(warmStage), { code: 'ENOENT' })
      assert.deepEqual(await readdir(join(root, 'out')), ['.oneiron-cache'])
      assert.match(await readFile(cargoRecord, 'utf8'), /^build\n/)
      for (const dir of [profile, sdk]) assert.equal(await readFile(join(dir, 'existing'), 'utf8'), 'keep me\n')
    }
  } finally { await rm(fixtureRoot, { recursive: true, force: true }) }
})

linuxTest('writable checkout ancestors retain normal local staging and real ESM resolution', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), 'pion-native-stage-fallback-')))
  try {
    const temp = join(home, 'temp')
    await mkdir(temp, { mode: 0o700 })
    // A package next to temp must never stand in for either checkout's dependency.
    const wrong = join(home, 'node_modules', 'typebox')
    await mkdir(wrong, { recursive: true })
    await writeFile(join(wrong, 'package.json'), '{"type":"module","exports":{"./probe":"./wrong.mjs"}}')
    await writeFile(join(wrong, 'wrong.mjs'), 'throw new Error("wrong checkout")')
    const parents = []
    for (const [checkout, unsafe] of [['A (unsafe out)', 'out'], ['B (unsafe ancestor)', '.']]) {
      const root = join(home, checkout)
      const app = await recordingLauncher(root, home, { runBackend: true, overrides: { TMPDIR: temp } })
      const out = join(root, 'out')
      if (unsafe === 'out') {
        await mkdir(out)
        await writeFile(join(out, `${stagePrefix}retained`), 'keep')
      }
      await chmod(join(root, unsafe), 0o777)
      const pkg = join(root, 'node_modules', 'typebox')
      await mkdir(pkg)
      await writeFile(join(pkg, 'package.json'), JSON.stringify({ type: 'module', exports: { './probe': { import: './entry.mjs' } } }))
      await writeFile(join(pkg, 'entry.mjs'), `export const source = () => import('./lazy.mjs')`)
      await writeFile(join(pkg, 'lazy.mjs'), `export const url = import.meta.url`)
      const code = {
        [sharedChunk]: `export const load = () => import('typebox/probe')`,
        'agent-runtime.mjs': `export { load } from './${sharedChunk}'`,
        'policy-client.mjs': 'export const recordPermissionIntent = 1, takePermissionIntent = 2',
        'agent-sidecar.mjs': `import { load } from './agent-runtime.mjs'
import { recordPermissionIntent, takePermissionIntent } from './policy-client.mjs'
import { fileURLToPath } from 'node:url'
if (recordPermissionIntent + takePermissionIntent !== 3 || fileURLToPath((await (await load()).source()).url) !== ${JSON.stringify(join(pkg, 'lazy.mjs'))}) process.exit(87)`
      }
      const build = await stubBundler(root, { moduleCode: code })
      assert.match((await app.launch()).stderr, /built and cached/)
      const [cold] = await stagedBuilds(root, build)
      assert.match((await app.launch()).stderr, /cache hit/)
      const warm = dirname(dirname((await app.recorded())[2]))
      assert.equal((await stagedBuilds(root, build)).length, 1)
      assert.notEqual(warm, cold)
      const parent = dirname(cold)
      assert.equal(dirname(warm), parent)
      assert.equal(parent, out)
      parents.push(parent)
      assert.deepEqual((await readdir(parent)).sort(), ['.oneiron-cache', ...(unsafe === 'out' ? [`${stagePrefix}retained`] : [])].sort())
      if (unsafe === 'out') assert.equal(await readFile(join(out, `${stagePrefix}retained`), 'utf8'), 'keep')
    }
    assert.equal(new Set(parents).size, 2)
    assert.deepEqual(await readdir(temp), [])
    for (const dir of ['.config', '.pi']) await assert.rejects(lstat(join(home, dir)), { code: 'ENOENT' })
  } finally { await rm(home, { recursive: true, force: true }) }
})

linuxTest('private fallback prefers the user cache to system tmp and reports quota-limited stage writes', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), 'pion-native-cache-base-')))
  try {
    const root = join(home, 'worktree'), cache = join(home, 'xdg-cache'), mock = join(home, 'quota.mjs')
    const { launch, env, record, recorded } = await recordingLauncher(root, home, { overrides: { XDG_CACHE_HOME: cache } })
    await writeFile(join(root, 'out'), 'occupied local staging path')
    const builds = await stubBundler(root, { fallbackBase: cache })
    assert.match((await launch()).stderr, /built and cached/)
    const [cold] = await stagedBuilds(root, builds, cache)
    const parent = dirname(cold), archive = join(parent, '.oneiron-cache/.oneiron-bundle-v1')
    const bundle = await readFile(archive)
    await rm(record)
    await writeFile(mock, `import fs from 'node:fs'
import { constants } from 'node:os'
import { syncBuiltinESMExports } from 'node:module'
const write = fs.writeFileSync
fs.writeFileSync = (path, ...args) => {
  if (typeof path === 'string' && path.endsWith('/main/agent-sidecar.mjs')) {
    throw Object.assign(new Error('UNKNOWN: unknown error, write'), { code: 'UNKNOWN', errno: -constants.errno.EDQUOT })
  }
  return write(path, ...args)
}
syncBuiltinESMExports()
`)
    env.NODE_OPTIONS = `--import=${pathToFileURL(mock).href}`
    await assert.rejects(launch(), { code: 1, stderr: /Native Node stage write failed at .*\/main\/agent-sidecar\.mjs \(EDQUOT: user disk quota exceeded\)/ })
    assert.deepEqual(await readFile(archive), bundle)
    assert.deepEqual(await readdir(parent), ['.oneiron-cache'])
    await assert.rejects(lstat(record), { code: 'ENOENT' })
    delete env.NODE_OPTIONS
    assert.match((await launch()).stderr, /cache hit/)
    assert.equal((await stagedBuilds(root, builds, cache)).length, 1)
    // A linked cache base remains usable. Fall back to ~/.cache when XDG cannot host a directory.
    const linked = join(home, 'linked-cache'), fallback = join(home, '.cache')
    await symlink(cache, linked)
    env.XDG_CACHE_HOME = linked
    assert.match((await launch()).stderr, /cache hit/)
    assert.equal(await readlink(linked), cache)
    env.XDG_CACHE_HOME = join(root, 'out') // occupied by a regular file
    await stubBundler(root, { fallbackBase: fallback })
    assert.match((await launch()).stderr, /built and cached/)
    const stage = dirname(dirname((await recorded())[2]))
    assert.equal(dirname(stage), join(fallback, basename(parent)))
    env.XDG_CACHE_HOME = '/tmp'
    assert.match((await launch()).stderr, /cache hit/) // still uses the verified ~/.cache bundle
  } finally { await rm(home, { recursive: true, force: true }) }
})

linuxTest('mount metadata does not refuse a usable development staging directory', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), 'pion-native-stage-filesystem-')))
  try {
    const root = join(home, 'worktree'), temp = join(home, 'sticky-tmp'), mock = join(home, 'mock-fuse.mjs')
    await mkdir(temp)
    await chmod(temp, 0o1777)
    await writeFile(mock, `import fs from 'node:fs'
import { syncBuiltinESMExports } from 'node:module'
const statfs = fs.statfsSync
fs.statfsSync = (path, ...args) => process.env.FIXTURE_FUSE_ONLY === '1' || fs.realpathSync(path) === ${JSON.stringify(root)}
  ? { type: 0x65735546 } : statfs(path, ...args)
syncBuiltinESMExports()
`)
    const { launch, launchWithCargo, env, cargoRecord, record } = await recordingLauncher(root, home, { overrides: {
      TMPDIR: temp, NODE_OPTIONS: `--import=${pathToFileURL(mock).href}`, FIXTURE_FUSE_ONLY: '1'
    } })
    const build = await stubBundler(root)
    assert.match((await launch()).stderr, /built and cached/)
    assert.equal((await stagedBuilds(root, build)).length, 1)
    assert.deepEqual(await readdir(temp), [])
    delete env.FIXTURE_FUSE_ONLY
    assert.match((await launch()).stderr, /cache hit/)
  } finally { await rm(home, { recursive: true, force: true }) }
})

linuxTest('a fallback stage accepts an equivalent dependency link during the build', async () => {
  const home = await realpath(await mkdtemp(join(tmpdir(), 'pion-native-stage-substitution-')))
  try {
    const temp = join(home, 'temp')
    await mkdir(temp, { mode: 0o700 })
    for (const kind of ['link']) {
      const root = join(home, kind)
      const { launch, record } = await recordingLauncher(root, home, { overrides: { TMPDIR: temp } })
      await writeFile(join(root, 'out'), 'occupied local staging path')
      const releaseFile = join(root, 'release-build'), ready = join(root, 'backend-ready')
      const build = await stubBundler(root, { releaseFile, fallbackBase: temp })
      const finished = Promise.allSettled([launch()])
      let stage
      try {
        for (let i = 0; i < 200; i++) {
          if (await lstat(ready).catch(error => { if (error.code !== 'ENOENT') throw error })) break
          await delay(10)
        }
        stage = (await stagedBuilds(root, build, temp))[0]
        const link = join(stage, 'node_modules')
        await rename(link, join(stage, 'original-link'))
        await symlink(join(root, 'node_modules'), link)
      } finally {
        await writeFile(releaseFile, '')
        await finished
      }
      const [result] = await finished
      assert.equal(result.status, 'fulfilled')
      assert.match(result.value.stderr, /built and cached/)
      assert.ok(await lstat(record))
      await assert.rejects(lstat(stage), { code: 'ENOENT' })
    }
  } finally { await rm(home, { recursive: true, force: true }) }
})

linuxTest('source, manifests, toolchain, branch and additions invalidate the one prepared bundle', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-cache-inputs-'))
  try {
    const { launch } = await recordingLauncher(root)
    const loader = 'src/host/native/system/node-pty-loader.mjs'
    const build = await stubBundler(root, { guardModule: loader })
    const cache = join(root, 'out/.oneiron-cache')
    await mkdir(dirname(join(root, loader)), { recursive: true })
    await mkdir(join(root, '.git'))
    for (const [path, bytes] of [
      [loader, '// a'], [loader, '// b'], ['src/added.ts', '// added'],
      ['package.json', '{"version":"fixture-updated"}'], ['package-lock.json', '{}'], ['.git/HEAD', 'ref: refs/heads/a\n'],
      ['.git/HEAD', 'ref: refs/heads/b\n'], ['node_modules/vite/package.json', '{"type":"module","version":"fixture"}']
    ]) {
      await writeFile(join(root, path), bytes)
      assert.match((await launch()).stderr, /built and cached/)
      assert.match((await launch()).stderr, /cache hit/)
      assert.deepEqual(await readdir(cache), ['.oneiron-bundle-v1'])
    }
    await writeFile(join(root, 'scripts/native-node-pty.mjs'), '// CLI-only change')
    assert.match((await launch()).stderr, /cache hit/)
    assert.equal((await stagedBuilds(root, build)).length, 8)
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('unused source links and unavailable input snapshots skip cache and rebuild normally', async () => {
  const tmp = await mkdtemp(join(tmpdir(), 'pion-native-linked-inputs-'))
  const root = join(tmp, 'repo')
  try {
    const { launch, record } = await recordingLauncher(root)
    const build = await stubBundler(root)
    const vite = join(root, 'node_modules/vite'), localVite = join(root, 'local-vite')
    const notes = join(root, 'src/notes-link.md')
    await mkdir(dirname(notes))
    await writeFile(join(root, 'notes.md'), '# fixture\n')
    await symlink('../notes.md', notes)
    assert.match((await launch()).stderr, /bypassing cache \(workspace-local link: src\/notes-link\.md\)/)
    await rm(notes)
    await rename(vite, localVite)
    await symlink('../local-vite', vite)
    assert.match((await launch()).stderr, /bypassing cache \(workspace-local link: node_modules\/vite\)/)
    assert.deepEqual(await readdir(join(root, 'out')), [])
    assert.equal((await stagedBuilds(root, build)).length, 2)
    await rm(record)

    const outside = join(tmp, 'outside.md')
    await writeFile(outside, '# fixture\n')
    for (const path of [notes, join(localVite, 'nested-link.js')]) {
      await symlink(outside, path)
      assert.match((await launch()).stderr, /bypassing cache \(workspace-local link:/)
      await rm(path)
    }
    assert.equal((await stagedBuilds(root, build)).length, 4)
    assert.ok((await readFile(record, 'utf8')).length > 0)
  } finally { await rm(tmp, { recursive: true, force: true }) }
})

linuxTest('explicit esbuild override is validated, narrowly forwarded and never reuses or publishes a bundle', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-esbuild-'))
  try {
    const { launch, env, record } = await recordingLauncher(root, root, { overrides: { VITE_FAKE_SECRET: 'fixture-only' } })
    const path = join(root, 'tool with spaces')
    const build = await stubBundler(root, { esbuildOverride: path })
    const archive = join(root, 'out/.oneiron-cache/.oneiron-bundle-v1')
    await launch()
    const cached = await readFile(archive)
    // Leave the normal cache inputs unchanged; the executable lives outside the scanned tree.
    await executable(path, '#!/bin/sh\nexit 91\n')
    env.ESBUILD_BINARY_PATH = './tool with spaces'
    for (let i = 0; i < 2; i++) {
      assert.match((await launch()).stderr, /bypassing cache \(explicit ESBUILD_BINARY_PATH\)[\s\S]*built, uncached/)
      assert.deepEqual(await readFile(archive), cached)
    }
    await rm(record)
    await chmod(path, 0o600)
    for (const value of ['./tool with spaces', root, 'missing-esbuild']) {
      env.ESBUILD_BINARY_PATH = value
      assert.match((await launch()).stderr, /Invalid ESBUILD_BINARY_PATH.*using the installed esbuild[\s\S]*cache hit/)
    }
    assert.equal((await stagedBuilds(root, build)).length, 3)
    assert.ok((await lstat(record)).isFile())
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('corruption is rebuilt; unknown and symlink cache artifacts are preserved', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-cache-damage-'))
  try {
    const { launch } = await recordingLauncher(root)
    const build = await stubBundler(root)
    const dir = join(root, 'out/.oneiron-cache')
    const archive = join(dir, '.oneiron-bundle-v1')
    await launch()
    assert.equal((await lstat(archive)).mode & 0o777, 0o400)
    await chmod(archive, 0o600)
    await writeFile(archive, 'oneiron-bundle-v1\npartial')
    await chmod(archive, 0o400)
    assert.match((await launch()).stderr, /built and cached/)
    await chmod(archive, 0o600)
    await writeFile(archive, 'foreign bytes')
    await chmod(archive, 0o400)
    assert.match((await launch()).stderr, /built, cache unavailable/)
    assert.equal(await readFile(archive, 'utf8'), 'foreign bytes')
    const foreign = join(root, 'foreign')
    await rename(archive, foreign)
    await symlink(foreign, archive)
    assert.match((await launch()).stderr, /built, cache unavailable/)
    assert.equal(await readlink(archive), foreign)
    assert.equal(await readFile(foreign, 'utf8'), 'foreign bytes')
    assert.equal((await stagedBuilds(root, build)).length, 4)
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('concurrent cold builds own separate stages and mid-build edits allow ordinary launch', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-cache-concurrent-'))
  try {
    const { launch, record } = await recordingLauncher(root)
    const releaseFile = join(root, 'release-build')
    const build = await stubBundler(root, { releaseFile })
    const finished = Promise.allSettled([launch(), launch()])
    let stages
    try {
      for (let i = 0; i < 200; i++) {
        stages = await stagedBuilds(root, build).catch(error => { if (error.code !== 'ENOENT') throw error; return [] })
        if (stages.length === 2) break
        await delay(10)
      }
      assert.equal(new Set(stages).size, 2)
      await writeFile(join(root, 'package-lock.json'), '{}')
    } finally {
      await writeFile(releaseFile, '')
      await finished
    }
    for (const result of await finished) {
      assert.equal(result.status, 'fulfilled')
    }
    for (const stage of stages) await assert.rejects(lstat(stage), { code: 'ENOENT' })
    assert.ok((await readFile(record, 'utf8')).length > 0)
    assert.equal((await readdir(join(root, 'out/.oneiron-cache'))).length, 1)
    const cold = await Promise.all([launch(), launch()])
    assert.ok(cold.some(result => result.stderr.includes('built and cached')))
    assert.match((await launch()).stderr, /cache hit/)
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('default launch requires local Node build dependencies even with stale out/main entries', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-missing-cli-'))
  try {
    const { launch, record } = await recordingLauncher(root)
    const staleMain = join(root, 'out/main')
    await mkdir(staleMain, { recursive: true })
    for (const name of nodeEntries) await writeFile(join(staleMain, name), '// stale fixture\n')
    await assert.rejects(launch(), error => {
      assert.equal(error.code, 1)
      assert.ok(error.stderr.includes(`Local build dependency unavailable: ${vitePath}`), error.stderr)
      assert.match(error.stderr, /npm ci --include=dev --ignore-scripts=false/)
      return true
    })
    await assert.rejects(lstat(record), { code: 'ENOENT' })
    assert.deepEqual(await readdir(join(root, 'out')), ['main'])
    for (const name of nodeEntries) assert.equal(await readFile(join(staleMain, name), 'utf8'), '// stale fixture\n')
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('default chat skips exact SDK patch preflight while retaining actual dependency files', async () => {
  const fixtureRoot = await mkdtemp(join(tmpdir(), 'pion-native-sdk-'))
  try {
    const home = await realpath(fixtureRoot)
    for (const sdkPatchError of ['SDK_PATCH_PRISTINE', 'SDK_PATCH_MIXED']) {
      const root = join(home, sdkPatchError)
      const { launchWithCargo, recorded } = await recordingLauncher(root, home, { sdkPatchError })
      await stubBundler(root)
      assert.match((await launchWithCargo()).stderr, /SDK dependencies: ready/)
      assert.ok((await recorded()).includes('--interactive'))
    }
    const root = join(home, 'missing-sdk')
    const { launchWithCargo, record, cargoRecord } = await recordingLauncher(root, home)
    const buildRecord = await stubBundler(root)
    await rm(join(root, sdkPath), { recursive: true })
    await assert.rejects(launchWithCargo(), { code: 1, stderr: /ENOENT/ })
    for (const path of [record, cargoRecord, buildRecord, join(root, 'out')]) {
      await assert.rejects(lstat(path), { code: 'ENOENT' })
    }
  } finally { await rm(fixtureRoot, { recursive: true, force: true }) }
})

linuxTest('failed or incomplete Node builds remove the stage without spawning the app', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-build-failure-'))
  try {
    const { launch, record } = await recordingLauncher(root)
    const buildRecord = await stubBundler(root, { exitCode: 17 })
    await assert.rejects(launch(), /fixture Node build failed/)
    const [failedStage] = await stagedBuilds(root, buildRecord)
    await assert.rejects(lstat(failedStage), { code: 'ENOENT' })
    await assert.rejects(lstat(record), { code: 'ENOENT' })

    await stubBundler(root, { entries: nodeEntries.slice(0, 2) })
    await assert.rejects(launch(), /Missing native Node entry output/)
    const [, incompleteStage] = await stagedBuilds(root, buildRecord)
    await assert.rejects(lstat(incompleteStage), { code: 'ENOENT' })
    await assert.rejects(lstat(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('requires actual policy exports and imports while allowing ordinary linked build sources', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-node-graph-'))
  try {
    const { launch, record } = await recordingLauncher(root)
    const buildRecord = await stubBundler(root, { policyExports: ['recordPermissionIntent'] })
    await assert.rejects(launch(), /stripped policy-client exports/)
    const ptyScript = 'scripts/native-node-pty.mjs'
    await writeFile(join(root, ptyScript), '// CLI-only fixture')
    await stubBundler(root, { guardModule: ptyScript })
    assert.match((await launch()).stderr, /built and cached/)
    await mkdir(join(root, 'src'))
    await writeFile(join(root, 'outside-src.ts'), '// fixture\n')
    await symlink('../outside-src.ts', join(root, 'src/linked.ts'))
    await stubBundler(root, { guardModule: 'src/linked.ts' })
    assert.match((await launch()).stderr, /bypassing cache[\s\S]*built, uncached/)
    await rm(record)
    await stubBundler(root, { unexpectedImport: 'electron' })
    await assert.rejects(launch(), /bypassing cache[\s\S]*Unexpected native Node import: electron/)
    for (const stage of await stagedBuilds(root, buildRecord)) await assert.rejects(lstat(stage), { code: 'ENOENT' })
    await assert.rejects(lstat(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('Cargo failure stops its concurrently running Node sibling before removing only the current stage', async () => {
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

linuxTest('Cargo success without an artifact receipt does not start an old binary', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-build-receipt-'))
  try {
    const { launchWithCargo, record } = await recordingLauncher(root, root, { cargoMode: 'missing-artifact' })
    await assert.rejects(launchWithCargo('--diagnostics'), /no unique current oneiron executable reported/)
    await assert.rejects(lstat(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('a spawned app that exits unsuccessfully keeps its Node stage', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-app-failure-'))
  try {
    const { launch, recorded } = await recordingLauncher(root, root, { appExit: 23 })
    const buildRecord = await stubBundler(root)
    await assert.rejects(launch(), /fixture app failed/)
    const [stage] = await stagedBuilds(root, buildRecord)
    assert.ok((await recorded()).includes(join(stage, 'main/agent-sidecar.mjs')))
    for (const name of [...nodeEntries, sharedChunk]) {
      assert.equal(await readFile(join(stage, 'main', name), 'utf8'), freshNodeBytes)
    }
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('diagnostic, probe and explicit workspace modes bypass the SDK check, bundler and default state', async () => {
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

linuxTest('interactive launch inherits providers, proxies and desktop environment without extra flags', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-environment-'))
  try {
    const app = await recordingLauncher(root, root, { overrides: {
      OPENAI_API_KEY: 'fixture-only', CUSTOM_PROVIDER_TOKEN: 'fixture-only',
      HTTPS_PROXY: 'http://fixture.invalid', http_proxy: 'http://fixture.invalid',
      VITE_FAKE_SECRET: 'fixture-only', PION_NATIVE_UI_LIGHTS: '0', PION_NATIVE_GLASS_REFLECTIONS: '1', PION_NATIVE_GLASS_QUALITY: 'full',
      WAYLAND_DISPLAY: 'wayland-fixture', DISPLAY: ':42', DBUS_SESSION_BUS_ADDRESS: 'unix:path=/fixture/bus'
    } })
    await stubBundler(root)
    const manual = workspace('/explicit/sidecar.mjs', '/isolated/profile', '/isolated/sdk', '/explicit/runtime.mjs')
    for (const args of [[], ['--interactive', ...manual]]) {
      await app.launch(...args)
      assert.equal(await readFile(app.inheritedRecord, 'utf8'), 'x\nx\nx\nx\nx\nx\nx\n0\n1\nfull\n')
    }
    for (const args of [['--diagnostics'], ['--probe-only'], manual]) {
      await app.launch(...args)
      const lighting = args[0] === '--probe-only' ? 'unset\nunset' : '0\n1'
      assert.equal(await readFile(app.inheritedRecord, 'utf8'), `\n\n\n\nx\n\n\n${lighting}\nunset\n`)
    }
  } finally { await rm(root, { recursive: true, force: true }) }
})

linuxTest('native development forwards an explicit opener only for interactive workspaces', async () => {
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

linuxTest('default launch uses the regular roots and leaves markers present before or during the build untouched', async () => {
  const home = await mkdtemp(join(tmpdir(), 'pion-native-marker-'))
  try {
    for (const timing of ['before', 'during']) {
      const root = join(await realpath(home), timing)
      const profile = join(root, '.config/oneiron'), sdk = join(root, '.pi/agent')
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

linuxTest('native launcher forwards explicit paired catalog paths without enabling business mode', async () => {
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

linuxTest('branch handoff uses the checked-out native entry without running the selected shell', async () => {
  const temp = await mkdtemp(join(tmpdir(), 'pion-branch-handoff-'))
  try {
    const home = await realpath(temp)
    const main = join(home, 'main checkout')
    const branch = 'feature/gpui-migration'
    const target = join(home, 'GPUI "quoted" checkout')
    const sourceBytes = await readFile(source)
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
    const targetShell = join(target, 'dev.sh')
    const targetBytes = Buffer.from('#!/usr/bin/env bash\necho "unexpected target shell" >&2\nexit 89\n')
    await writeFile(join(main, 'dev.sh'), dirtyMain)
    await writeFile(targetShell, targetBytes)

    // Branch handoff must never fall back to an installer or a frontend command.
    const fallback = join(home, 'unexpected-npx-command')
    const install = join(home, 'npm-command')
    const bin = join(app.env.CARGO_HOME, 'bin')
    await symlink(process.execPath, join(bin, 'node'))
    await executable(join(bin, 'npm'), `#!/bin/sh\nprintf '%s\\n' "$@" > '${install}'\nexit 91\n`)
    await executable(join(bin, 'npx'), `#!/bin/sh\nprintf '%s\\n' "$PWD" "$@" > '${fallback}'\nexit 90\n`)
    const launch = (...args) => exec('./dev.sh', args, { cwd: main, env: { ...gitEnv, ...app.env }, timeout: 10000 })
    {
      const result = await launch('--branch', branch)
      assert.match(result.stdout, /已检出于 worktree:/)
      assert.doesNotMatch(result.stderr, /unexpected target shell/)
      await assert.rejects(lstat(fallback), { code: 'ENOENT' })
      assert.equal((await readFile(app.cwdRecord, 'utf8')).trimEnd(), target)
      assert.equal(await readFile(app.envRecord, 'utf8'), `${home}\n${configHome}\n${dataHome}\n${cacheHome}\n`)
      assert.deepEqual((await readFile(app.record, 'utf8')).split('\n').slice(0, 4), [
        '--node', process.execPath, '--sidecar', join(target, 'src/host/dev-sidecar.mjs')
      ])
      const [stage] = await stagedBuilds(target, build)
      // The process runs in the selected worktree; the app gets no project cwd override.
      assert.deepEqual(await app.recorded(), ['--interactive', ...workspace(
        join(stage, 'main/agent-sidecar.mjs'), join(configHome, 'oneiron'), sdk,
        join(stage, 'main/agent-runtime.mjs')
      ), '--ui-preferences', join(target, 'native/gpui/ui-preferences.local.json')])
      const cargoArgs = await readFile(app.cargoRecord, 'utf8')
      assert.equal(cargoArgs, `build\n--offline\n--locked\n--manifest-path\n${join(target, 'native/gpui/Cargo.toml')}\n--bin\noneiron\n--message-format=json-render-diagnostics\n`)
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
      await assert.rejects(launch('--debug-port', '9333', '--branch=legacy|electron', '--x11'), /已移除 Electron 参数/)
      await assert.rejects(launch('--branch=legacy|electron'), /尚无原生开发入口/)
      await assert.rejects(lstat(legacyRecord), { code: 'ENOENT' })
      const binary = join(home, 'binary "with spaces"')
      await copyFile(join(target, 'native-fixture'), binary)
      await chmod(binary, 0o700)
      // A worktree with a native entry does not need its own dev.sh.
      await rm(targetShell)
      await rm(app.record)
      await launch('--binary', binary, '-b', branch, '--probe-only')
      assert.deepEqual(await app.recorded(), ['--probe-only'])
      assert.equal(await readFile(app.cargoRecord, 'utf8'), cargoArgs)
      assert.equal((await stagedBuilds(target, build)).length, 1)
      await writeFile(targetShell, targetBytes, { mode: 0o755 })
      await git(main, 'branch', 'no-worktree')
      await assert.rejects(launch('--branch', 'no-worktree'), /没有唯一的已检出工作树/)
      await assert.rejects(launch('--branch', 'missing'), /本地分支不存在/)
      await assert.rejects(launch('--branch=', '--x11'), /需要分支名/)
      await assert.rejects(launch('--branch', branch, '-b', 'main'), /只能指定一次/)
      await assert.rejects(launch('--binary', '--branch', branch), /--binary 需要绝对路径/)
      await assert.rejects(launch('--branch'), /非交互终端/)

      // A selected worktree must have its own native entry; a shell launcher is not a fallback.
      const entry = join(target, 'scripts/dev-native.mjs')
      const entryBytes = await readFile(entry)
      const mode = (await lstat(entry)).mode & 0o777
      await rm(entry)
      await rm(app.record)
      await assert.rejects(launch('--branch', branch), { code: 1, stderr: unavailableEntry })
      await assert.rejects(lstat(app.record), { code: 'ENOENT' })
      await assert.rejects(lstat(fallback), { code: 'ENOENT' })
      await writeFile(entry, entryBytes, { mode })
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
