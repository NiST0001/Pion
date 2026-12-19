// Source contracts and synthetic runtime files only. No network, native loads or tool execution.
import assert from 'node:assert/strict'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { parse } from 'yaml'
import { loadCiPty, stageCiNode } from '../../scripts/desktop-package/ci-runtime.mjs'
import { sha256 } from '../../scripts/native-package.mjs'

const source = readFileSync(new URL('../../.github/workflows/desktop-installers.yml', import.meta.url), 'utf8')
const workflow = parse(source)
const job = workflow.jobs.installer
const steps = job.steps
const action = name => steps.find(step => step.uses?.startsWith(`actions/${name}@`))
const rows = job.strategy.matrix.include
const targets = rows.filter(row => row.edition !== 'lite')

test('cache compiled dependencies after pinning Rust and before fetching locked inputs', () => {
  for (const { steps } of [job, workflow.jobs.linux]) {
    const index = steps.findIndex(step => step.uses?.startsWith('Swatinem/rust-cache@'))
    assert.match(steps[index - 1].run, /rustup toolchain install/)
    assert.match(steps[index + 1].run, /cargo fetch --locked/)
    assert.equal(steps[index].with.workspaces, 'native/gpui')
    assert.match(steps[index].with.key, /matrix.target.*matrix.edition.*rust-toolchain.toml/)
  }
})

test('each Mac architecture builds the two edition pairs concurrently; Windows builds both in order', () => {
  assert.equal(rows.length, 5)
  for (const arch of ['arm64', 'x64']) {
    const pair = rows.filter(row => row.platform === 'darwin' && row.arch === arch)
    assert.deepEqual(pair.map(row => [row.edition, row.bundled]), [['lite', 'agent'], ['creation', 'full']])
    for (const row of pair) {
      assert.equal(row.target, pair[1].target)
      assert.equal(row.installer, 'Oneiron-*-' + row.edition + '-macos-' + arch + '.dmg')
    }
  }
  assert.equal(steps.find(step => step.name === 'Build Lite').if, "matrix.edition != 'creation'")
  assert.equal(steps.find(step => step.name === 'Build Creation').if, "matrix.edition != 'lite'")
  assert.equal(rows.find(row => row.platform === 'win32').edition, undefined)
})

test('desktop installers require manual approval and only upload unsigned media for the native targets', () => {
  assert.deepEqual(Object.keys(workflow.on), ['workflow_dispatch'])
  const inputs = workflow.on.workflow_dispatch.inputs
  assert.equal(inputs.authorize_ci_dependencies.default, false)
  assert.equal(workflow.jobs.dependencies.uses, './.github/workflows/desktop-runtime.yml')
  assert.equal(job.needs, 'dependencies')
  assert.match(job.if, /inputs.authorize_ci_dependencies.*needs.dependencies.result == 'success'/)
  assert.deepEqual(workflow.permissions, { contents: 'read', actions: 'read' })
  assert.deepEqual(action('checkout').with, { ref: '${{ github.sha }}', 'persist-credentials': false })
  assert.deepEqual(targets.map(({ os, platform, arch, target, installer }) => [os, platform, arch, target, installer]), [
    ['windows-2025', 'win32', 'x64', 'x86_64-pc-windows-msvc', 'Oneiron-*-windows-x64-setup.exe'],
    ['macos-15', 'darwin', 'arm64', 'aarch64-apple-darwin', 'Oneiron-*-creation-macos-arm64.dmg'],
    ['macos-15-intel', 'darwin', 'x64', 'x86_64-apple-darwin', 'Oneiron-*-creation-macos-x64.dmg']
  ])
  assert.equal(job['runs-on'], '${{ matrix.os }}')
  assert.equal(job.env.CARGO_BUILD_TARGET, '${{ matrix.target }}')
  assert.equal(action('setup-node').with.architecture, '${{ matrix.arch }}')
  assert.match(action('setup-node').with['node-version'], /^\d+\.\d+\.\d+$/)
  const commands = steps.filter(step => step.run).map(step => step.run).join('\n')
  assert.match(commands, /npm ci .*--include=dev .*--include=optional .*--ignore-scripts.*\nnode scripts\/apply-sdk-patches\.mjs\nnode scripts\/desktop-package\/ci-runtime\.mjs/)
  const fetch = steps.find(step => step.run?.includes('cargo fetch --locked --target ${{ matrix.target }}'))
  assert.equal(fetch['working-directory'], 'native/gpui')
  assert.match(commands, /ISCC\.exe/)
  assert.match(commands, /npm run build -- --without-creation.*--output out\/lite.*npm run build\n.*--output out\/desktop --lite out\/lite\/oneiron --installer/s)
  assert.match(commands, /cargo tree .*--target .*rust-licenses\.txt/s)
  const probes = steps.filter(step => step.run?.endsWith('--probe-only'))
  assert.deepEqual(probes.map(step => step.if), ["runner.os == 'Windows'", "runner.os == 'Windows'", "runner.os == 'macOS'"])
  for (const probe of probes) {
    const edition = probe.run.includes('lite') ? 'lite' : 'desktop'
    const stage = steps.findIndex(step => step.if === probe.if && step.run?.includes('--output out/' + edition))
    assert.ok(stage >= 0 && stage < steps.indexOf(probe))
    assert.ok(steps.indexOf(probe) < steps.findIndex(step => step.uses?.startsWith('actions/upload-artifact@')))
  }
  const assets = action('download-artifact')
  assert.equal(inputs.runtime_run_id.default, '')
  assert.equal(assets.with['run-id'], '${{ inputs.runtime_run_id || github.run_id }}')
  assert.match(commands, /desktop-runtime\/prepare.mjs .*--hindsight /)
  const bundled = steps.find(step => step.uses?.startsWith('actions/upload-artifact@'))
  assert.equal(bundled.if, "runner.os == 'macOS'")
  assert.equal(bundled.with.path, 'out/desktop/Oneiron-*-${{ matrix.bundled }}-macos-*.dmg')
  assert.ok(commands.includes('--output out/desktop --edition ${{ matrix.edition }} --installer'))
  const upload = steps.at(-1)
  assert.equal(upload.with.path, 'out/desktop/${{ matrix.installer }}')
  assert.equal(upload.with['if-no-files-found'], 'error')
  assert.doesNotMatch(source, /secrets\.|codesign|signtool|notarytool|gh release|--publish/i)
})

test('desktop workflows build Windows, macOS and Linux; Linux probes the unpacked archive before upload', () => {
  const checks = parse(readFileSync(new URL('../../.github/workflows/desktop-platforms.yml', import.meta.url), 'utf8'))
  for (const check of Object.values(checks.jobs)) {
    assert.deepEqual(check.strategy.matrix.include.map(row => row.os), ['ubuntu-24.04', 'windows-2025', 'macos-15', 'macos-15-intel'])
  }
  assert.deepEqual(Object.keys(workflow.jobs), ['dependencies', 'installer', 'linux'])
  const linux = workflow.jobs.linux
  assert.equal(linux.if, job.if)
  assert.equal(linux['runs-on'], 'ubuntu-24.04')
  assert.equal(linux.needs, 'dependencies')
  assert.equal(linux.steps.find(step => step.uses?.startsWith('actions/download-artifact@')).with['run-id'], action('download-artifact').with['run-id'])
  assert.deepEqual(linux.strategy.matrix.include, [
    { edition: 'lite', bundled: 'agent', flag: '--without-creation' },
    { edition: 'creation', bundled: 'full', flag: '--with-creation' }
  ])
  const commands = linux.steps.map(step => step.run).join('\n')
  assert.match(commands, /npm rebuild node-pty.*install-local\.sh \$\{\{ matrix\.flag \}\}.*tar -czf.*tar -xzf.*\.\/oneiron --probe-only.*require\('.*node-pty'\)/s)
  const upload = linux.steps.at(-1)
  assert.match(upload.uses, /^actions\/upload-artifact@/)
  assert.ok(upload.with.name.includes('${{ matrix.edition }}'))
  assert.equal(upload.with.path, 'Oneiron-*-${{ matrix.edition }}-linux-x64.tar.gz')
  const bundled = linux.steps.find(step => step.with?.path === 'Oneiron-*-${{ matrix.bundled }}-linux-x64.tar.gz')
  assert.equal(bundled.with['if-no-files-found'], 'error')
  assert.match(commands, /tar -czf .*matrix\.edition.*tar -xf .*postgres hindsight-facts-v1-dev4.*tar -czf .*matrix\.bundled/s)
  assert.doesNotMatch(source, /Oneiron-bots-|bots-.*\.tar\.gz/)
})

test('dependency builds cover every installer architecture and verify the relocated payload before upload', () => {
  const runtime = parse(readFileSync(new URL('../../.github/workflows/desktop-runtime.yml', import.meta.url), 'utf8'))
  assert.deepEqual(Object.keys(runtime.on).sort(), ['workflow_call', 'workflow_dispatch'])
  const build = runtime.jobs.runtime
  const rows = build.strategy.matrix.include
  assert.deepEqual(rows.map(row => row.id).sort(), ['darwin-arm64', 'darwin-x64', 'linux-x64', 'win32-x64'])
  const windows = build.steps.find(step => step.if === "runner.os == 'Windows'")
  assert.match(windows.run, /VsDevCmd\.bat.*where nmake.*CC=cl.*build\.py/s)
  assert.match(build.steps.at(-2).run, /mv payload relocated.*smoke\.py relocated.*tar -cf runtime\.tar/s)
  assert.equal(build.steps.at(-1).with.name, 'oneiron-runtime-${{ matrix.id }}')
})

function fixture(t) {
  const dir = mkdtempSync(join(tmpdir(), 'desktop ci '))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}

for (const { platform, arch } of targets) test(`${platform}-${arch} stages the probed Node, license and selected PTY prebuild`, async t => {
  const root = fixture(t)
  const windows = platform === 'win32'
  const name = windows ? 'node.exe' : 'bin/node'
  const runtime = join(root, 'runtime')
  const executable = join(root, 'dist', name)
  const bytes = Buffer.alloc(128)
  if (windows) {
    bytes.write('MZ'); bytes.writeUInt32LE(64, 60); bytes.write('PE\0\0', 64); bytes.writeUInt16LE(0x8664, 68)
  } else {
    bytes.writeUInt32LE(0xfeedfacf); bytes.writeUInt32LE(arch === 'x64' ? 0x01000007 : 0x0100000c, 4)
  }
  mkdirSync(dirname(executable), { recursive: true })
  writeFileSync(executable, bytes)
  const version = 'v24.1.0'
  const identity = { platform, arch, version, modules: '137', sha256: sha256(bytes) }
  const bundled = windows || arch === 'arm64'
  if (bundled) writeFileSync(join(root, 'dist/LICENSE'), 'bundled license')
  const node = await stageCiNode({ runtime, platform, arch, executable }, {
    probe(input) {
      assert.deepEqual(input, { platform, arch, executable: join(runtime, 'node', name) })
      assert.deepEqual(readFileSync(input.executable), bytes)
      return identity
    },
    request(url) {
      assert.equal(bundled, false)
      assert.equal(url, `https://raw.githubusercontent.com/nodejs/node/${version}/LICENSE`)
      return new Response('tagged license')
    }
  })
  assert.deepEqual(JSON.parse(readFileSync(join(runtime, 'metadata/node-probe.json'), 'utf8')), identity)
  assert.equal(readFileSync(join(runtime, 'node/LICENSE'), 'utf8'), bundled ? 'bundled license' : 'tagged license')
  const dir = join(root, 'prebuilds', `${platform}-${arch}`)
  for (const file of windows ? ['conpty/conpty.dll', 'conpty/OpenConsole.exe'] : ['spawn-helper']) {
    mkdirSync(dirname(join(dir, file)), { recursive: true })
    writeFileSync(join(dir, file), bytes)
  }
  const loaded = []
  loadCiPty(node, root, path => loaded.push(path))
  const addons = windows ? ['conpty.node', 'conpty_console_list.node'] : ['pty.node']
  assert.deepEqual(loaded, [...addons.map(name => join(dir, name)), root])
})

test('a missing Node license fails preparation before writing runtime metadata', async t => {
  const runtime = fixture(t)
  const executable = join(runtime, 'fixture.exe')
  writeFileSync(executable, 'fixture')
  await assert.rejects(stageCiNode({ runtime, executable, platform: 'win32', arch: 'x64' }, {
    probe: () => ({ version: 'v24.1.0' }), request: () => new Response(null, { status: 404 })
  }), /LICENSE: HTTP 404/)
  assert.equal(existsSync(join(runtime, 'metadata/node-probe.json')), false)
})
