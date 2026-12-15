import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'
import { buildNativeArtifacts, nativeBuildOptions } from '../../scripts/build-native.mjs'
import { buildNativeNode, nativeCargoArguments, NATIVE_ENTRIES } from '../../scripts/native-dev-runtime.mjs'

const installOptions = args => nativeBuildOptions(args, { install: true })

test('build and install default to creation; a reused GPUI binary requires a matching edition choice', async () => {
  const manifest = fileURLToPath(new URL('../../native/gpui/Cargo.toml', import.meta.url))
  assert.match(await readFile(manifest, 'utf8'), /\[features\]\s+default = \["creation"\]\s+creation = \[\]/)
  const defaults = nativeCargoArguments(manifest)
  assert.ok(!defaults.includes('--no-default-features'))
  for (const parse of [nativeBuildOptions, installOptions]) {
    assert.deepEqual(parse([]), { creation: true })
    assert.deepEqual(nativeCargoArguments(manifest, parse(['--with-creation'])), defaults)
    assert.deepEqual(nativeCargoArguments(manifest, parse(['--without-creation'])), [...defaults, '--no-default-features'])
    assert.throws(() => parse(['--with-creation', '--without-creation']))
    assert.throws(() => parse(['--without-creation', '--without-creation']))
  }
  const binary = '/local build/pion-native-dev'
  assert.deepEqual(installOptions(['--binary', binary]), { binary, creation: true })
  assert.deepEqual(installOptions(['--binary', binary, '--without-creation']), { binary, creation: false })
  assert.throws(() => installOptions(['--binary', 'relative']))
  assert.throws(() => installOptions(['--node-only']))
  assert.throws(() => nativeBuildOptions(['--binary', binary]))
})

async function creationFixture(t) {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-creation-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  // A local Vite entry allows the dev cache to exercise real builds without linked inputs.
  const vite = new URL('../../node_modules/vite/dist/node/index.js', import.meta.url).href
  await mkdir(join(root, 'node_modules/vite/dist/node'), { recursive: true })
  await writeFile(join(root, 'node_modules/vite/package.json'), '{"type":"module"}')
  await writeFile(join(root, 'node_modules/vite/dist/node/index.js'), `export { build } from ${JSON.stringify(vite)}`)
  await writeFile(join(root, 'package.json'), '{"version":"1.0.0"}')
  for (const file of ['shared/creation.ts', 'shared/capabilities.ts', 'host/native/business/creation.ts',
    'main/atomic-json-file.ts', 'main/agent/creation-tool.ts']) {
    const dest = join(root, 'src', file)
    await mkdir(dirname(dest), { recursive: true })
    await copyFile(new URL(`../../src/${file}`, import.meta.url), dest)
  }
  await mkdir(join(root, 'src/main/creation'))
  await writeFile(join(root, 'src/shared/events.ts'), 'export const events = []')
  await writeFile(join(root, 'src/main/creation/workspace.ts'), `import { events } from '../../shared/events'
    events.push('load workspace')
    export class CreationWorkspace {
      constructor() { events.push('open workspace') }
      async run({ op }) {
        if (op === 'preview') return (await import('./media')).preview()
        return { notice: op }
      }
    }`)
  await writeFile(join(root, 'src/main/creation/media.ts'), `import { events } from '../../shared/events'
    events.push('load media')
    export const preview = () => ({ notice: 'preview' })`)
  const entries = {
    'agent-sidecar': `export { creationInstalled } from '../shared/creation'
      export { ONEIRON_TOOLS, RENAMED_TOOLS } from '../shared/capabilities'
      export { events } from '../shared/events'
      export { createCreationDomain } from './native/business/creation'`,
    'agent-runtime': `import { creationInstalled } from '../shared/creation'
      export async function loadTool(options, policy) {
        const creation = creationInstalled && !options.noExtensions ? policy?.creation : undefined
        if (creation && await creation.enabled()) {
          const { createCreationTool } = await import('./agent/creation-tool')
          return createCreationTool(creation.call)
        }
      }`,
    'policy-client': 'export function recordPermissionIntent() {} export function takePermissionIntent() {}',
    'data-migration': 'export function createMigrationTool() {} export function createNativeDataMigration() {}'
  }
  for (const [name, path] of Object.entries(NATIVE_ENTRIES)) {
    await writeFile(join(root, path), entries[name] ?? 'export const fixture = true')
  }
  return root
}

test('Vite keeps the settings route in Lite and trims the workspace, media and tool imports', async t => {
  const root = await creationFixture(t)
  const binary = join(root, 'prebuilt GPUI')
  for (const options of [{ creation: true }, { creation: false }, nativeBuildOptions(['--node-only', '--without-creation']),
    installOptions(['--with-creation', '--binary', binary])]) {
    const stage = await mkdtemp(join(root, 'stage-'))
    const production = !!(options.binary || options.nodeOnly)
    const { names, executable } = production ? await buildNativeArtifacts(root, stage, options)
      : { names: await buildNativeNode(root, stage, options) }
    assert.equal(executable, options.binary)
    if (production) for (const name of Object.keys(NATIVE_ENTRIES)) assert.ok(names.includes(`${name}.mjs`))
    const main = join(stage, 'main')
    const included = options.creation
    const code = (await Promise.all(names.map(name => readFile(join(main, name), 'utf8')))).join('\n')
    assert.doesNotMatch(code, /__PION_CREATION__/)
    // Only the three optional modules use dynamic imports or external packages in this fixture.
    if (!included) assert.doesNotMatch(code, /\bimport\s*\(/)
    for (const marker of ['load workspace', 'load media', '@earendil-works/pi-coding-agent', 'typebox']) {
      assert.equal(code.includes(marker), included, marker)
    }
    const entry = await import(pathToFileURL(join(main, 'agent-sidecar.mjs')))
    const runtime = await import(pathToFileURL(join(main, 'agent-runtime.mjs')))
    assert.equal(entry.ONEIRON_TOOLS.creation, 'oneiron_creation')
    assert.equal(entry.RENAMED_TOOLS.get('pion_creation'), entry.ONEIRON_TOOLS.creation)
    const file = join(stage, 'creation/settings.json')
    const saved = JSON.stringify({ enabled: true, recentLimit: 17 })
    if (!included) {
      await mkdir(dirname(file))
      await writeFile(file, saved)
    }
    let changes = 0
    const domain = entry.createCreationDomain({ userData: stage, changed() { changes++ }, actor: () => ({ kind: 'bot', id: 'fixture' }) })
    const run = (op, args = {}) => domain.execute(op, args, { assertCurrent() {} })
    const policy = { creation: { enabled: domain.enabled, call: (_id, command) => domain.call({ cwd: stage }, command) } }
    assert.deepEqual((await run('settings')).settings, { installed: included, enabled: included, recentLimit: 8 })
    assert.equal(await runtime.loadTool({ noExtensions: true }, policy), undefined)
    assert.equal(await runtime.loadTool({}, { creation: { enabled: () => false } }), undefined)
    assert.deepEqual(entry.events, [])
    // Supply the tool's static imports only after loading the entries. No SDK startup or project access.
    if (included) {
      for (const [pkg, body] of Object.entries({
        '@earendil-works/pi-coding-agent': 'export const defineTool = spec => spec',
        typebox: `export { Type } from ${JSON.stringify(import.meta.resolve('typebox'))}`
      })) {
        const dir = join(main, 'node_modules', pkg)
        await mkdir(dir, { recursive: true })
        await writeFile(join(dir, 'package.json'), '{"type":"module","exports":"./index.js"}')
        await writeFile(join(dir, 'index.js'), body)
      }
    }
    const tool = await runtime.loadTool({}, policy)
    assert.equal(tool?.name, included ? entry.ONEIRON_TOOLS.creation : undefined)
    assert.deepEqual(entry.events, [])
    const home = run('home')
    const off = run('configure', { enabled: false })
    const next = run('preview')
    // Already registered when queued, but the module will be off by dispatch time.
    if (included) await assert.rejects(tool.execute('queued', { op: 'home' }), /创作已关闭/)
    assert.equal((await next).error, included ? '创作已关闭' : '请先安装创作组件')
    assert.equal(await runtime.loadTool({}, policy), undefined)
    if (included) {
      assert.equal((await home).notice, 'home')
      assert.equal((await off).settings.enabled, false)
      assert.equal(changes, 1)
      await assert.rejects(tool.execute('stale', { op: 'home' }), /请在创作窗口操作/)
      assert.deepEqual(entry.events, ['load workspace', 'open workspace'])
      assert.equal((await run('configure', { enabled: true })).settings.enabled, true)
      assert.equal(changes, 2)
      const restored = await runtime.loadTool({}, policy)
      assert.equal(restored.name, entry.ONEIRON_TOOLS.creation)
      assert.deepEqual(entry.events, ['load workspace', 'open workspace'])
      const reply = await restored.execute('restored', { op: 'home' })
      assert.equal(JSON.parse(reply.content[0].text).notice, 'home')
      assert.equal((await run('preview')).notice, 'preview')
      assert.deepEqual(entry.events, ['load workspace', 'open workspace', 'open workspace', 'load media'])
    } else {
      assert.ok((await home).error)
      assert.ok((await off).error)
      assert.equal(await runtime.loadTool({}, { creation: { enabled: () => true } }), undefined)
      assert.equal(await readFile(file, 'utf8'), saved)
      assert.equal(changes, 0)
    }
    await domain.shutdown()
  }
})

test('development worker and warm cache follow the same edition, including CLI overrides',
  { skip: process.platform !== 'linux' }, async t => {
    const root = await creationFixture(t)
    await mkdir(join(root, 'scripts'))
    for (const name of ['dev-native.mjs', 'native-dev-runtime.mjs', 'native-dev-cache.mjs']) {
      await copyFile(new URL(`../../scripts/${name}`, import.meta.url), join(root, 'scripts', name))
    }
    const sdk = join(root, 'node_modules/@earendil-works/pi-coding-agent')
    await mkdir(join(sdk, 'dist/modes/rpc'), { recursive: true })
    await writeFile(join(sdk, 'package.json'), '{"type":"module"}')
    await writeFile(join(sdk, 'dist/modes/rpc/rpc-client.js'), '')
    await writeFile(join(sdk, 'dist/config.js'), 'export const getAgentDir = () => process.env.HOME + "/fixture-sdk"')
    const binary = join(root, 'inspect-entry')
    await writeFile(binary, `#!/bin/sh
exec "$2" --input-type=module -e '
  if (process.argv.some(arg => arg.endsWith("-creation"))) process.exit(1)
  const entry = process.argv[process.argv.indexOf("--read-only-entry") + 1]
  console.log("fixture:" + (await import(entry)).creationInstalled)
' -- "$@"`, { mode: 0o755 })
    const launch = async (installed, hit, args, env = {}) => {
      const { stdout, stderr } = await promisify(execFile)(process.execPath,
        ['scripts/dev-native.mjs', '--binary', binary, ...args], { cwd: root, env: { HOME: root, PATH: '/usr/bin:/bin', ...env } })
      assert.match(stdout, new RegExp(`fixture:${installed}`))
      assert.match(stderr, hit ? /ready \(cache hit\)/ : /built and cached/)
    }
    await launch(true, false, [])
    await launch(true, true, ['--with-creation'])
    await launch(false, false, ['--without-creation'])
    await launch(false, true, [], { PION_NATIVE_DEV_CREATION: '0' })
    await launch(true, false, ['--with-creation'], { PION_NATIVE_DEV_CREATION: '0' })
  })
