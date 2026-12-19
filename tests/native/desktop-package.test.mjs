// Synthetic binaries only. Never invoke the target runtime, installer, hdiutil or a desktop.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { runInNewContext } from 'node:vm'
import { desktopInstallers, stageDesktop } from '../../scripts/desktop-package/package.mjs'
import { NATIVE_ENTRIES, sha256 } from '../../scripts/native-package.mjs'

const cli = new URL('../../scripts/desktop-package/package.mjs', import.meta.url)
const sdk = 'node_modules/@earendil-works/pi-coding-agent'
const read = path => readFileSync(path, 'utf8')
function fixture(t, platform) {
  const source = realpathSync(mkdtempSync(join(tmpdir(), 'oneiron 包 ')))
  t.after(() => rmSync(source, { recursive: true, force: true }))
  const put = (name, data) => {
    const path = join(source, name)
    mkdirSync(dirname(path), { recursive: true })
    writeFileSync(path, data)
    return path
  }
  const windows = platform === 'win32'
  const arch = windows ? 'x64' : 'arm64'
  const bytes = Buffer.alloc(128)
  if (windows) {
    bytes.write('MZ'); bytes.writeUInt32LE(64, 60); bytes.write('PE\0\0', 64); bytes.writeUInt16LE(0x8664, 68)
  } else {
    bytes.writeUInt32LE(0xfeedfacf); bytes.writeUInt32LE(0x0100000c, 4)
  }
  const binary = put(`native/gpui/target/release/oneiron${windows ? '.exe' : ''}`, bytes)
  put('target/metadata/node-probe.json', JSON.stringify({ platform, arch, version: 'v24.1.0', modules: '137', sha256: sha256(bytes) }))
  put(windows ? 'target/node/node.exe' : 'target/node/bin/node', bytes)
  put('target/node/LICENSE', 'fixture Node license')
  put('target/metadata/rust-licenses.txt', 'example v1.0.0|MIT')
  put(windows ? 'target/node/libnode.dll' : 'target/node/lib/libnode.dylib', bytes)
  put('target/node/unused.txt', 'not a runtime library')
  put(windows ? 'target/Oneiron.ico' : 'target/Oneiron.icns', 'icon')
  put('target/runtime-assets/stage2/postgres/bin/initdb' + (windows ? '.exe' : ''), bytes)
  const hindsight = 'target/runtime-assets/stage2/hindsight-facts-v1-dev4'
  put(`${hindsight}/python/${windows ? 'python.exe' : 'bin/python3'}`, bytes)
  put(`${hindsight}/desktop/pion-hindsight.py`, 'fixture')
  put('target/runtime-assets/stage2/unrelated/settings.json', '{}')
  put('target/profile/auth.json', '{}')
  put('LICENSE', 'fixture Oneiron license')
  put('native/gpui/fonts/OFL.txt', 'fixture font license')
  put('native/licenses/THIRD_PARTY_NOTICES.md', 'fixture notices')
  for (const target of ['windows', 'macos', 'apple']) {
    put('native/gpui-' + target + '/NOTICE', target)
    put('native/gpui-' + target + '/LICENSE-APACHE', 'Apache-2.0')
  }
  // Use the two pinned public patch inputs; the SDK itself is never loaded.
  for (const name of ['scripts/native-dev-runtime.mjs', 'scripts/desktop-package/launch.mjs', 'native/gpui/icons/lily.png',
    `${sdk}/package.json`, `${sdk}/dist/modes/rpc/rpc-client.js`, `${sdk}/dist/modes/rpc/rpc-client.d.ts`]) {
    put(name, readFileSync(new URL(`../../${name}`, import.meta.url)))
  }
  const { name, version } = JSON.parse(read(join(source, sdk, 'package.json')))
  put(`${sdk}/dist/config.js`, 'export const getAgentDir = () => process.env.PI_CODING_AGENT_DIR')
  put('package.json', JSON.stringify({ version: '1.2.3', productName: 'Oneiron', dependencies: { [name]: version } }))
  const nested = `${sdk}/node_modules/nested`
  put('package-lock.json', JSON.stringify({ packages: { '': {}, [sdk]: { version }, [nested]: { version: '1' },
    'node_modules/node-pty': { version: '2' }, 'node_modules/tools': { dev: true } } }))
  put(`${nested}/package.json`, '{"version":"1"}')
  put(`${sdk}/node_modules/unlisted/package.json`, '{}')
  put('node_modules/node-pty/package.json', '{"version":"2", "main":"./lib/index.js"}')
  put('node_modules/node-pty/LICENSE', 'fixture PTY license')
  put('node_modules/node-pty/lib/index.js', '')
  put('node_modules/node-pty/build/Release/pty.node', 'host-only')
  if (windows) {
    for (const name of ['worker/conoutSocketWorker', 'shared/conout', 'conpty_console_list_agent']) put(`node_modules/node-pty/lib/${name}.js`, '')
  }
  for (const name of windows ? ['conpty.node', 'conpty_console_list.node', 'conpty/conpty.dll', 'conpty/OpenConsole.exe'] : ['pty.node', 'spawn-helper']) {
    put(`node_modules/node-pty/prebuilds/${platform}-${arch}/${name}`, bytes)
  }
  for (const name of Object.keys(NATIVE_ENTRIES)) put(`out/main/${name}.mjs`, 'import "./oneiron-chunk-live.mjs"')
  put('out/main/oneiron-chunk-live.mjs', 'export const foo = () => import("./oneiron-chunk-lazy.mjs")')
  put('out/main/oneiron-chunk-lazy.mjs', 'export * from "./oneiron-chunk-live.mjs"')
  put('out/main/pion-chunk-old.mjs', 'retired build')
  return { source, options: { binary, main: join(source, 'out/main'), runtime: join(source, 'target'), output: join(source, 'new output') } }
}

for (const platform of ['win32', 'darwin']) test(`${platform} local package preserves the current service graph, relocatable startup and external profiles`, async t => {
  const { source, options } = fixture(t, platform)
  const { root, installer, release } = await stageDesktop(options, source)
  const windows = platform === 'win32'
  assert.equal(release, 'blocked')
  assert.equal(read(join(root, 'node/LICENSE')), 'fixture Node license')
  assert.equal(read(join(root, 'native/licenses/target-rust.txt')), 'example v1.0.0|MIT')
  const inventory = JSON.parse(read(join(root, 'native/licenses/target-node.json')))
  assert.equal(inventory.node.platform, platform)
  assert.ok(inventory.packages.some(pkg => pkg.path === 'node_modules/node-pty'))
  assert.ok(!inventory.packages.some(pkg => pkg.path === 'node_modules/tools'))
  assert.equal(read(join(root, 'runtime-assets/stage2/hindsight-facts-v1-dev4/desktop/pion-hindsight.py')), 'fixture')
  for (const target of platform === 'win32' ? ['windows'] : ['macos', 'apple']) {
    assert.equal(read(join(root, 'native/licenses/gpui-' + target, 'NOTICE')), target)
    assert.equal(read(join(root, 'native/licenses/gpui-' + target, 'LICENSE-APACHE')), 'Apache-2.0')
  }
  assert.ok(existsSync(join(root, windows ? 'node/libnode.dll' : 'node/lib/libnode.dylib')))
  assert.equal(read(join(root, windows ? 'Oneiron.ico' : '../Oneiron.icns')), 'icon')
  for (const path of ['profile', 'node/unused.txt', 'runtime-assets/stage2/unrelated', 'service/pion-chunk-old.mjs',
    'service/node_modules/node-pty/build', `service/${sdk}/node_modules/unlisted`]) assert.ok(!existsSync(join(root, path)), path)
  for (const path of ['native/licenses/THIRD_PARTY_NOTICES.md', 'service/oneiron-chunk-lazy.mjs', `service/${sdk}/node_modules/nested/package.json`,
    ...Object.keys(NATIVE_ENTRIES).map(name => `service/${name}.mjs`)]) assert.ok(existsSync(join(root, path)), path)
  if (windows) {
    assert.deepEqual(installer, { tool: 'ISCC.exe', args: ['Oneiron.iss'], file: 'Oneiron-1.2.3-windows-x64-setup.exe' })
    const iss = read(join(options.output, 'Oneiron.iss'))
    assert.match(iss, /PrivilegesRequired=lowest/)
    assert.match(iss, /Name: "bots"; Description: "智能体运行环境（心智和普通模式）.*Flags: unchecked/)
    assert.doesNotMatch(iss, /Name: "creation"/)
    assert.ok(iss.includes('Excludes: "\\runtime-assets"'))
    assert.ok(iss.includes('DefaultDirName={localappdata}\\Programs\\oneiron'))
    assert.ok(iss.includes('Filename: "{sys}\\wscript.exe"; Parameters: "//nologo //E:JScript ""{app}\\oneiron.js"""'))
    assert.doesNotMatch(iss, /runminimized/i)
    const cwd = 'D:\\中文 & 100% Oneiron'
    let invocation
    const shell = { Run: (...args) => { invocation = args } }
    runInNewContext(read(join(root, 'oneiron.js')), { WScript: { ScriptFullName: `${cwd}\\oneiron.js`, CreateObject: () => shell } })
    assert.equal(shell.CurrentDirectory, cwd)
    assert.deepEqual(invocation, ['".\\node\\node.exe" ".\\scripts\\desktop-package\\launch.mjs"', 0, false])
    assert.ok(iss.includes('OutputDir=.\r\nOutputBaseFilename=Oneiron-1.2.3-windows-x64-setup'))
    assert.ok(iss.includes('SetupIconFile=oneiron\\Oneiron.ico'))
    assert.ok(read(join(root, 'oneiron.cmd')).includes('"%~dp0node\\node.exe" "%~dp0scripts\\desktop-package\\launch.mjs" %*'))
    assert.doesNotMatch(iss, /\[(InstallDelete|Run|UninstallDelete)\]/i)
    for (const path of ['lib/worker/conoutSocketWorker.js', 'lib/shared/conout.js', 'lib/conpty_console_list_agent.js',
      'prebuilds/win32-x64/conpty/conpty.dll', 'prebuilds/win32-x64/conpty/OpenConsole.exe']) {
      assert.ok(existsSync(join(root, 'service/node_modules/node-pty', path)), path)
    }
  } else {
    assert.equal(installer.tool, '/usr/bin/hdiutil')
    assert.equal(installer.file, 'Oneiron-1.2.3-macos-arm64.dmg')
    assert.deepEqual(installer.args, ['create', '-volname', 'Oneiron', '-srcfolder', 'image', '-format', 'UDZO', installer.file])
    const entry = read(join(root, '../../MacOS/oneiron-launcher'))
    assert.ok(entry.includes('/../Resources/oneiron"'))
    assert.ok(entry.includes('exec "$app/node/bin/node" "$app/scripts/desktop-package/launch.mjs" "$@"'))
    const plist = read(join(root, '../../Info.plist'))
    assert.match(plist, /CFBundleExecutable<\/key><string>oneiron-launcher</)
    assert.match(plist, /CFBundleIconFile<\/key><string>Oneiron\.icns</)
    assert.match(plist, /NSMicrophoneUsageDescription/)
    assert.match(plist, /CFBundleVersion<\/key><string>1\.2\.3</)
    for (const path of ['../../MacOS/oneiron-launcher', '../../MacOS/Oneiron', 'node/bin/node', 'service/node_modules/node-pty/prebuilds/darwin-arm64/spawn-helper']) {
      if (process.platform !== 'win32') assert.ok(statSync(join(root, path)).mode & 0o111, path)
    }
  }
  const moved = join(source, 'moved package #1')
  renameSync(options.output, moved)
  renameSync(join(source, 'node_modules'), join(source, 'offline sources'))
  const installed = join(moved, windows ? 'oneiron' : 'image/Oneiron.app/Contents/Resources/oneiron')
  const launch = join(installed, 'scripts/desktop-package/launch.mjs')
  const require = createRequire(join(installed, 'service/agent-sidecar.mjs'))
  assert.equal(require.resolve('node-pty'), join(installed, 'service/node_modules/node-pty/lib/index.js'))
  const env = { HOME: source, USERPROFILE: source, PION_USER_DATA_DIR: join(source, 'test profile'),
    PI_CODING_AGENT_DIR: join(source, 'test SDK'), ...(process.platform === 'win32' && { SystemRoot: process.env.SystemRoot }) }
  const run = args => execFileSync(process.execPath, args, { env, cwd: source, encoding: 'utf8' }).trim()
  assert.equal(run([launch, '--version']), 'Oneiron 1.2.3')
  const result = JSON.parse(run(['--input-type=module', '-e', `
    import { desktopLaunch } from ${JSON.stringify(pathToFileURL(launch).href)}
    console.log(JSON.stringify(await Promise.all([[], ['--probe-only']].map(args => desktopLaunch(args, '${platform}')))))`]))
  const [app, probe] = result
  assert.equal(app.cwd, installed)
  assert.equal(app.executable, join(installed, windows ? 'bin/oneiron.exe' : '../../MacOS/Oneiron'))
  assert.deepEqual(readFileSync(app.executable), readFileSync(options.binary))
  const base = ['--node', join(installed, windows ? 'node/node.exe' : 'node/bin/node'), '--sidecar', join(installed, 'service/diagnostic-sidecar.mjs')]
  assert.deepEqual(app.argv, [...base, '--interactive', '--read-only-entry', join(installed, 'service/agent-sidecar.mjs'),
    '--read-only-user-data', env.PION_USER_DATA_DIR, '--read-only-sdk-agent-dir', env.PI_CODING_AGENT_DIR,
    '--read-only-runtime-entry', join(installed, 'service/agent-runtime.mjs'), '--ui-preferences', join(env.PION_USER_DATA_DIR, 'ui-preferences.local.json')])
  assert.deepEqual(probe.argv, [...base, '--probe-only'])
  assert.equal(probe.env.PION_USER_DATA_DIR, undefined)
  if (!windows && process.platform !== 'win32') {
    // Run the relocated Finder shim against the host Node only, stopping at the version query.
    const node = join(installed, 'node/bin/node')
    rmSync(node)
    symlinkSync(process.execPath, node)
    const version = execFileSync(join(installed, '../../MacOS/oneiron-launcher'), ['-psn_0_123', '--version'], { env, cwd: source, encoding: 'utf8' })
    assert.equal(version.trim(), 'Oneiron 1.2.3')
  }
  assert.ok(!existsSync(env.PION_USER_DATA_DIR))
})

for (const [edition, bundled] of [['lite', 'agent'], ['creation', 'full']]) {
  test(`macOS emits ${edition} before adding the complete runtime to ${bundled}`, async t => {
    const { source, options } = fixture(t, 'darwin')
    const staged = await stageDesktop({ ...options, edition }, source)
    const media = desktopInstallers(staged, options.runtime, edition)
    const stage = join(staged.root, 'runtime-assets/stage2')
    assert.equal(media.next().value.file, `Oneiron-1.2.3-${edition}-macos-arm64.dmg`)
    assert.ok(!existsSync(stage))
    const image = media.next().value
    assert.equal(image.file, `Oneiron-1.2.3-${bundled}-macos-arm64.dmg`)
    assert.equal(image.args.at(-1), image.file)
    assert.ok(existsSync(join(stage, 'postgres/bin/initdb')))
    assert.ok(existsSync(join(stage, 'hindsight-facts-v1-dev4/python/bin/python3')))
    assert.equal(media.next().done, true)
  })
}

test('macOS skips the bundled edition for a database-only runtime', async t => {
  const { source, options } = fixture(t, 'darwin')
  rmSync(join(options.runtime, 'runtime-assets/stage2/hindsight-facts-v1-dev4'), { recursive: true })
  const staged = await stageDesktop({ ...options, edition: 'lite' }, source)
  assert.deepEqual([...desktopInstallers(staged, options.runtime, 'lite')], [staged.installer])
  assert.ok(!existsSync(join(staged.root, 'runtime-assets')))
})

test('Windows optional creation selects the executable and service graph as a pair', async t => {
  const { source, options } = fixture(t, 'win32')
  const { root: lite } = await stageDesktop({ ...options, edition: 'lite', output: join(source, 'lite stage') }, source)
  assert.ok(!existsSync(join(lite, 'runtime-assets')))
  writeFileSync(join(lite, 'service/agent-sidecar.mjs'), 'export const lite = true')
  const { root } = await stageDesktop({ ...options, lite }, source)
  const iss = read(join(options.output, 'Oneiron.iss'))
  assert.match(iss, /Name: "creation"; Description: "创作工作台 .*Flags: unchecked/)
  assert.ok(iss.includes('Excludes: "\\bin,\\service,\\runtime-assets"'))
  assert.match(iss, /Name: "bots"; .*Flags: unchecked/)
  assert.ok(iss.includes('DestDir: "{app}\\runtime-assets"; Tasks: bots;'))
  for (const [dir, condition] of [['lite', 'not creation'], ['oneiron', 'creation']]) {
    for (const file of ['bin\\oneiron.exe', 'service\\*.mjs']) {
      assert.ok(iss.split('\n').some(line => line.includes(`Source: "${dir}\\${file}"`) && line.includes(`Tasks: ${condition};`)))
    }
  }
  assert.equal(read(join(options.output, 'lite/service/agent-sidecar.mjs')), 'export const lite = true')
  assert.doesNotMatch(read(join(root, 'service/agent-sidecar.mjs')), /lite = true/)
  assert.ok(!existsSync(join(options.output, 'lite/service/node_modules')))
})

test('Windows offers only the available bot modes and omits the task without PostgreSQL', async t => {
  const { source, options } = fixture(t, 'win32')
  const stage = join(options.runtime, 'runtime-assets/stage2')
  rmSync(join(stage, 'hindsight-facts-v1-dev4'), { recursive: true })
  await stageDesktop(options, source)
  assert.match(read(join(options.output, 'Oneiron.iss')), /智能体运行环境（仅心智模式）/)
  rmSync(join(stage, 'postgres'), { recursive: true })
  const output = join(source, 'standalone')
  await stageDesktop({ ...options, output }, source)
  assert.doesNotMatch(read(join(output, 'Oneiron.iss')), /\[Tasks\]|Tasks: bots/)
})

test('package command reuses Cargo release and out/main without build or installer commands', t => {
  const help = execFileSync(process.execPath, [fileURLToPath(cli), '--help'], { encoding: 'utf8' })
  assert.match(help, /\[--binary GPUI_RELEASE\]/)
  for (const platform of ['win32', 'darwin']) {
    const { source, options } = fixture(t, platform)
    const icon = platform === 'win32' ? 'Oneiron.ico' : 'Oneiron.icns'
    rmSync(join(options.runtime, icon))
    const env = { HOME: source, USERPROFILE: source, ...(process.platform === 'win32' && { SystemRoot: process.env.SystemRoot }) }
    if (platform === 'darwin') {
      env.CARGO_TARGET_DIR = join(source, 'cargo target')
      env.CARGO_BUILD_TARGET = 'aarch64-apple-darwin'
      mkdirSync(env.CARGO_TARGET_DIR)
      renameSync(join(source, 'native/gpui/target'), join(env.CARGO_TARGET_DIR, env.CARGO_BUILD_TARGET))
    }
    execFileSync(process.execPath, ['--input-type=module', '-e', `
      import { runDesktopPackage } from ${JSON.stringify(cli.href)}
      await runDesktopPackage(['--runtime', 'target', '--output', 'new output'], process.cwd())
    `], { env, cwd: source })
    const executable = platform === 'win32' ? 'oneiron/bin/oneiron.exe' : 'image/Oneiron.app/Contents/MacOS/Oneiron'
    assert.ok(existsSync(join(options.output, executable)))
    const data = readFileSync(join(options.output, platform === 'win32' ? 'oneiron' : 'image/Oneiron.app/Contents/Resources', icon))
    const dimensions = offset => {
      assert.equal(data.toString('ascii', offset + 1, offset + 4), 'PNG')
      assert.equal(data.readUInt32BE(offset + 16), data.readUInt32BE(offset + 20))
      return data.readUInt32BE(offset + 16)
    }
    if (platform === 'win32') {
      assert.equal(data.readUInt32LE(), 0x10000)
      const sizes = Array.from({ length: data.readUInt16LE(4) }, (_, index) => {
        const entry = 6 + index * 16
        const size = dimensions(data.readUInt32LE(entry + 12))
        assert.equal(data[entry] || 256, size)
        return size
      })
      assert.ok(sizes.includes(16) && sizes.includes(48) && sizes.includes(256))
    } else {
      assert.equal(data.toString('ascii', 0, 4), 'icns')
      assert.equal(data.readUInt32BE(4), data.length)
      const variants = {}
      for (let offset = 8; offset < data.length; offset += data.readUInt32BE(offset + 4)) {
        variants[data.toString('ascii', offset, offset + 4)] = dimensions(offset + 8)
      }
      assert.equal(variants.icp4, 16)
      assert.equal(variants.ic14, 512)
      assert.equal(variants.ic10, 1024)
    }
    assert.ok(!existsSync(join(options.output, platform === 'win32' ? 'Oneiron-1.2.3-windows-x64-setup.exe' : 'image/Applications')))
  }
})

test('source-built PTY keeps its helper beside the native module and skips build intermediates', async t => {
  const { source, options } = fixture(t, 'darwin')
  const pty = join(source, 'node_modules/node-pty')
  const release = join(pty, 'build/Release')
  rmSync(release, { recursive: true })
  renameSync(join(pty, 'prebuilds/darwin-arm64'), release)
  writeFileSync(join(release, 'build.o'), 'skip')
  const { root } = await stageDesktop(options, source)
  const staged = join(root, 'service/node_modules/node-pty/prebuilds/darwin-arm64')
  assert.ok(existsSync(join(staged, 'pty.node')) && existsSync(join(staged, 'spawn-helper')))
  assert.ok(!existsSync(join(staged, 'build.o')))
})

test('staging rejects a different GPUI machine and a missing lazy chunk without invoking tools', async t => {
  const { source, options } = fixture(t, 'win32')
  const bytes = readFileSync(options.binary)
  bytes.writeUInt16LE(0xaa64, 68)
  writeFileSync(options.binary, bytes)
  await assert.rejects(stageDesktop(options, source), /Binary target mismatch/)
  assert.ok(!existsSync(options.output))
  bytes.writeUInt16LE(0x8664, 68)
  writeFileSync(options.binary, bytes)
  rmSync(join(options.main, 'oneiron-chunk-lazy.mjs'))
  await assert.rejects(stageDesktop(options, source), /oneiron-chunk-lazy/)
  assert.ok(!existsSync(join(options.output, 'Oneiron.iss')))
})
