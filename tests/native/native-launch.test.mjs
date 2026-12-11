// Pure metadata and injected EventEmitters only. No child, candidate bytes, profiles or helper IO.
import test from 'node:test'
import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import { NATIVE_ENTRIES, RELEASE_BLOCKERS, requiredSdkFiles } from '../../scripts/native-package.mjs'
import { launchNativeCandidate, nativeLaunchCommand, nativeLaunchEnvironment, planNativeInstallation,
  planNativeUninstall, prepareNativeLaunch } from '../../scripts/native-launch.mjs'
import { nativeLaunchCli, parseNativeLaunchArgs } from '../../scripts/native-launch-cli.mjs'

const roots = { candidate: '/synthetic/candidate', userData: '/synthetic/native-profile',
  sdkAgentDir: '/synthetic/native-sdk', legacyRoot: '/synthetic/legacy', mode: 'read-only' }
const environment = { WAYLAND_DISPLAY: 'wayland-fixture', XDG_RUNTIME_DIR: '/synthetic/runtime' }
function manifestFixture({ pty = false, sdkVersion = '1.4.0' } = {}) {
  const node = { version: 'v24.1.0', modules: '137', platform: 'linux', arch: 'x64', sha256: 'a'.repeat(64) }
  const paths = [['bin/pion-native', 'gpui'], ['node/bin/node', 'node'],
    ...Object.keys(NATIVE_ENTRIES).map(name => [`service/${name}.mjs`, 'service']),
    ...requiredSdkFiles(sdkVersion).map(path => [path, 'sdk']),
    ...['node-probe.json', 'bundle-receipt.json', 'production-dependencies.json', 'rust-dependencies.json', 'license-evidence.json'].map(file => [`metadata/${file}`, 'metadata']),
    ...(pty ? [['native-modules/node-pty/manifest.json', 'native-module']] : [])]
  return { schemaVersion: 2, platform: 'linux', arch: 'x64', node, sdk: { version: sdkVersion, hostPatchVersion: 1 },
    pty: pty ? { status: 'candidate', root: 'native-modules/node-pty' } : { status: 'unavailable' },
    entries: Object.fromEntries(Object.keys(NATIVE_ENTRIES).map(name => [name, `service/${name}.mjs`])),
    files: paths.map(([path, component]) => ({ path, component, version: component === 'node' ? node.version : '1.4.0',
      size: 1, sha256: node.sha256, executable: component === 'node' || component === 'gpui', license: 'MIT', provenance: 'synthetic fixture only' })),
    release: 'blocked', blockers: [...RELEASE_BLOCKERS] }
}
function fakeChild() {
  const child = new EventEmitter()
  child.stdio = [null, new EventEmitter(), new EventEmitter()]
  for (const stream of child.stdio.slice(1)) stream.resume = () => {}
  return child
}
function dependencies(manifest = manifestFixture()) {
  const calls = [], child = fakeChild()
  return { calls, child, options: {
    hostPlatform: 'linux', hostArch: 'x64', inheritedEnvironment: environment,
    resolvePath: async value => value,
    checkCandidate: async candidate => { calls.push(['check', candidate]); return { status: 'candidate-bytes-checked', manifest } },
    processFactory: (...args) => { calls.push(['spawn', ...args]); return child }
  } }
}
const cliPaths = ['--candidate', roots.candidate, '--user-data', roots.userData,
  '--sdk-agent-dir', roots.sdkAgentDir, '--legacy-root', roots.legacyRoot]

test('import/default/plan stay metadata-only pending with immutable independent roots', async () => {
  assert.equal((await nativeLaunchCli([])).status, 'pending')
  const plan = await nativeLaunchCli(['--plan', ...cliPaths], { checkCandidate: () => assert.fail('plan must not read'), processFactory: () => assert.fail('plan must not spawn') })
  assert.equal(plan.status, 'pending'); assert.equal(plan.release, 'blocked')
  assert.ok(Object.isFrozen(plan)); assert.ok(Object.isFrozen(plan.blockers))
  for (const input of [{ ...roots, userData: '/synthetic/candidate/data' }, { ...roots, sdkAgentDir: '/synthetic/legacy/sdk' },
    { ...roots, sdkAgentDir: roots.userData }, { ...roots, legacyRoot: undefined }, { ...roots, userData: 'relative' }]) assert.throws(() => prepareNativeLaunch(input))
})

test('CLI has unique explicit action and no make-default/install/fallback surface', () => {
  assert.equal(parseNativeLaunchArgs([]).action, 'pending')
  for (const args of [['--plan', '--launch'], ['--launch', '--launch'], cliPaths, ['--make-default'], ['--install'], ['--plan', '--candidate'], ['--plan', '--mode', 'read-only', '--mode', 'interactive']]) assert.throws(() => parseNativeLaunchArgs(args))
})

test('argv uses checked package identities, paired library roots and independent config root', () => {
  const command = nativeLaunchCommand(prepareNativeLaunch({ ...roots, cwd: '/synthetic/project with spaces' }), manifestFixture({ sdkVersion: '1.5.2', pty: true }))
  assert.equal(command.executable, '/synthetic/candidate/bin/pion-native')
  for (const name of ['agent-sidecar', 'profile-sidecar', 'diagnostic-sidecar', 'agent-runtime', 'policy-client', 'data-migration']) assert.equal(command.layout.entries[name], `/synthetic/candidate/service/${name}.mjs`)
  assert.equal(command.layout.manifest, '/synthetic/candidate/native-runtime.manifest.json')
  assert.deepEqual(command.argv.slice(0, 4), ['--node', '/synthetic/candidate/node/bin/node', '--sidecar', '/synthetic/candidate/service/diagnostic-sidecar.mjs'])
  assert.ok(command.argv.includes(roots.sdkAgentDir))
  assert.ok(command.argv.includes('--catalog-coding-root')); assert.ok(command.argv.includes('--catalog-ai-root'))
  assert.ok(!command.argv.includes('--interactive')); assert.ok(!command.argv.includes('--node-pty-root'))
  assert.ok(!command.argv.includes('--notification-executable'))
  const incomplete = manifestFixture()
  incomplete.files = incomplete.files.filter(file => !file.path.endsWith('/pi-ai/package.json'))
  assert.ok(!nativeLaunchCommand(prepareNativeLaunch(roots), incomplete).argv.includes('--catalog-ai-root'))
})

test('SDK pins and administrative release evidence stay outside ordinary launch argv', () => {
  const manifest = manifestFixture()
  manifest.sdk = { version: 'future-sdk', hostPatchVersion: 99 }
  manifest.blockers = []
  manifest.release = 'local-only'
  assert.equal(nativeLaunchCommand(roots, manifest).executable, '/synthetic/candidate/bin/pion-native')
})

test('interactive helpers require explicit mode, candidate P6 identity and helper path', () => {
  assert.throws(() => prepareNativeLaunch({ ...roots, notificationExecutable: '/synthetic/helper' }), /Read-only/)
  const plan = prepareNativeLaunch({ ...roots, mode: 'interactive', notificationExecutable: '/synthetic/helper' })
  const withPty = nativeLaunchCommand(plan, manifestFixture({ pty: true }))
  assert.ok(withPty.argv.includes('--interactive')); assert.ok(withPty.argv.includes('--node-pty-root'))
  assert.ok(withPty.argv.includes('/synthetic/helper'))
  assert.ok(!nativeLaunchCommand(plan, manifestFixture()).argv.includes('--node-pty-root'))
})

test('environment retains display connection only; SDK/Cua/Node and inherited HOME are discarded', () => {
  const env = nativeLaunchEnvironment({ ...environment, NODE_OPTIONS: '--require malicious', HOME: '/legacy/home', PATH: '/legacy/bin',
    PI_CODING_AGENT_DIR: '/legacy/sdk', PION_COMPUTER_USE_AGENT_DEVELOPMENT: '1', PION_NATIVE_DEV_FIXTURE: 'chat',
    ELECTRON_RUN_AS_NODE: '1', LD_PRELOAD: '/legacy/preload', LANG: 'en_US.UTF-8' }, '/actual/home')
  assert.deepEqual(env, { LANG: 'en_US.UTF-8', ...environment, HOME: '/actual/home' })
  assert.equal(nativeLaunchEnvironment({ HOME: '/legacy/home' }).HOME, undefined)
})

test('execution checks before spawn, preserves original child and observes actual exit/close/all stdio', async () => {
  const fake = dependencies()
  const running = await launchNativeCandidate(roots, fake.options)
  assert.equal(running.child, fake.child)
  assert.deepEqual(fake.calls.map(call => call[0]), ['check', 'spawn'])
  const options = fake.calls[1][3]
  assert.equal(options.shell, false); assert.deepEqual(options.stdio, ['ignore', 'pipe', 'pipe'])
  assert.deepEqual(options.env, environment)
  assert.equal(running.receipt().status, 'unknown')
  fake.child.emit('exit', 0, null)
  assert.equal(running.receipt().status, 'unknown')
  fake.child.emit('close', 0, null)
  fake.child.stdio[1].emit('close')
  assert.equal(running.receipt().status, 'unknown')
  fake.child.stdio[2].emit('close')
  assert.equal((await running.settled).status, 'process-closed')
  assert.equal(running.stop, undefined); assert.equal(running.kill, undefined)
})

test('missing exit, signal and stream error fail only the closed process', async () => {
  for (const variant of ['missing-exit', 'signal', 'stream-error', 'nonzero', 'spawn-error']) {
    const fake = dependencies(), running = await launchNativeCandidate(roots, fake.options)
    if (variant !== 'missing-exit') fake.child.emit('exit', variant === 'signal' ? null : 0, variant === 'signal' ? 'SIGTERM' : null)
    if (variant === 'stream-error') fake.child.stdio[1].emit('error', Object.assign(new Error('private text'), { code: 'EIO' }))
    if (variant === 'spawn-error') fake.child.emit('error', Object.assign(new Error('private text'), { code: 'ENOENT' }))
    fake.child.emit('close', variant === 'nonzero' ? 1 : 0, null)
    for (const stream of fake.child.stdio.slice(1)) stream.emit('close')
    const result = await running.settled
    assert.equal(result.status, 'failed'); assert.equal(result.release, 'blocked')
    assert.ok(!JSON.stringify(result).includes('private text'))
  }
})

test('check failure, aliases into old roots, mismatched target and missing Wayland prevent spawning', async () => {
  for (const override of [
    { checkCandidate: async () => { throw new Error('byte mismatch') } },
    { checkCandidate: async () => ({ status: 'pending' }) },
    { resolvePath: async value => value === roots.sdkAgentDir ? '/synthetic/legacy/sdk' : value },
    { hostArch: 'arm64' }, { hostPlatform: 'darwin' }, { inheritedEnvironment: {} }
  ]) {
    const fake = dependencies()
    await assert.rejects(launchNativeCandidate(roots, { ...fake.options, ...override }))
    assert.ok(!fake.calls.some(call => call[0] === 'spawn'))
  }
})

test('installation/upgrade/uninstall remain immutable blocked proposals with program ownership only', () => {
  const options = { ...roots, prefix: '/synthetic/native-install', versionDirectory: '/synthetic/native-install/v-next', manifest: manifestFixture() }
  const plan = planNativeInstallation(options), removal = planNativeUninstall(options)
  assert.equal(plan.status, 'blocked'); assert.equal(plan.launcherName, 'pion-native')
  assert.ok(Object.isFrozen(plan.files)); assert.ok(Object.isFrozen(removal.files))
  assert.ok(removal.files.every(file => file.startsWith(options.versionDirectory + '/')))
  assert.ok(!removal.files.some(file => file.startsWith(roots.userData) || file.startsWith(roots.sdkAgentDir) || file.startsWith(roots.legacyRoot)))
  assert.equal(planNativeInstallation({ ...options, acceptance: { allPassed: true } }).status, 'blocked')
  for (const extra of [{ prefix: roots.legacyRoot }, { versionDirectory: '/synthetic/other-version' }]) assert.throws(() => planNativeInstallation({ ...options, ...extra }))
  const bad = structuredClone(options); bad.manifest.files[0].path = '../native-profile/auth.json'
  assert.throws(() => planNativeUninstall(bad))
})
