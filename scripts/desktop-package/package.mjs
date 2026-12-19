// Local assembly only. Reuse a release binary and the published Vite graph; do not build or run them.
import { execFileSync } from 'node:child_process'
import { chmodSync, copyFileSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { init, parse } from 'es-module-lexer'
import { botRuntimeAssets } from '../../src/main/postgres/assets.ts'
import { checkSdkPatch } from '../apply-sdk-patches.mjs'
import { NATIVE_ENTRIES, nativeBuildRuntime, nativeDevOutputName, nativeNodeSupportsSdk } from '../native-dev-runtime.mjs'
import { validateNodePtyIdentity } from '../native-node-pty.mjs'
import { sha256, verifyBinaryTarget } from '../native-package.mjs'
import { desktopPaths } from './launch.mjs'

const project = resolve(import.meta.dirname, '../..')
const json = file => JSON.parse(readFileSync(file, 'utf8').replace(/^\uFEFF/, ''))
const usage = `node scripts/desktop-package/package.mjs --runtime TARGET_ROOT --output NEW_DIR
  [--binary GPUI_RELEASE] [--main out/main] [--modules node_modules] [--lite LITE_PION_DIR] [--edition lite|creation] [--installer]
默认复用 npm run build 的 release/oneiron[.exe] 和 out/main。
目标取 TARGET_ROOT/metadata/node-probe.json。默认只装配；--installer 在目标系统调用 ISCC.exe 或 hdiutil。`

function copy(source, dest, executable = false) {
  mkdirSync(dirname(dest), { recursive: true })
  copyFileSync(source, dest)
  if (executable) chmodSync(dest, 0o755)
}

// out/main also retains old chunks for running processes. Follow this edition's imports only.
async function copyService(main, service) {
  await init
  const names = new Set(Object.keys(NATIVE_ENTRIES).map(name => `${name}.mjs`))
  mkdirSync(service, { recursive: true })
  for (const name of names) {
    const code = readFileSync(join(main, name), 'utf8')
    const [imports] = parse(code, name)
    for (const { n } of imports) {
      if (n?.startsWith('./') && nativeDevOutputName(n.slice(2))) names.add(n.slice(2))
    }
    writeFileSync(join(service, name), code)
  }
}

function copyNode(executable, dest, windows) {
  copy(executable, dest, true)
  // Official Node is self-contained. Keep adjacent libraries from shared builds at their relative paths.
  for (const dir of windows ? ['.'] : ['.', '../lib']) {
    const source = join(dirname(executable), dir)
    if (!existsSync(source)) continue
    for (const file of readdirSync(source)) {
      if (file.toLowerCase().endsWith(windows ? '.dll' : '.dylib')) copy(join(source, file), join(dirname(dest), dir, file))
    }
  }
}

function copyPty(source, dest, node) {
  const target = `prebuilds/${node.platform}-${node.arch}`
  // npm_config_build_from_source removes prebuilds. Keep just one native directory, beside lib/.
  const input = join(source, existsSync(join(source, target)) ? target : 'build/Release')
  const windows = node.platform === 'win32'
  const entries = windows ? ['conpty.node', 'conpty_console_list.node'] : ['pty.node', 'spawn-helper']
  if (windows) {
    for (const file of ['conpty/conpty.dll', 'conpty/OpenConsole.exe', 'pty.node', 'winpty.dll', 'winpty-agent.exe']) {
      if (existsSync(join(input, file))) entries.push(file)
    }
  }
  for (const file of entries) {
    const path = join(input, file)
    verifyBinaryTarget(readFileSync(path), node)
    copy(path, join(dest, target, file), file === 'spawn-helper')
  }
  for (const name of ['package.json', 'LICENSE', 'lib']) {
    // Include the ConPTY worker, shared pipe names and process-list agent with the JS entry.
    cpSync(join(source, name), join(dest, name), { recursive: true, filter: path => !/\.(?:test\.js|map)$/.test(path) })
  }
}

function copyDependencies(packages, modules, service, node) {
  const inventory = []
  for (const [path, pkg] of Object.entries(packages)) {
    if (!path || pkg.dev) continue
    const source = join(modules, path.slice('node_modules/'.length))
    const dest = join(service, path)
    if (pkg.optional && !existsSync(source)) continue
    const installed = json(join(source, 'package.json'))
    if (installed.version !== pkg.version) throw new Error(`${path} 与锁文件版本不同`)
    inventory.push({ path, version: installed.version, license: installed.license ?? pkg.license ?? null })
    if (path === 'node_modules/node-pty') copyPty(source, dest, node)
    else cpSync(source, dest, { recursive: true, dereference: true, filter: file => basename(file) !== 'node_modules' })
  }
  return inventory
}

function copyBotAssets(runtime, root, node) {
  const { paths, bin, initdb, entry, python } = botRuntimeAssets('', node.platform)
  for (const [bundle, program] of [[paths.dirname(bin), initdb], [paths.dirname(paths.dirname(entry)), python]]) {
    const parts = bundle.split(paths.sep)
    const source = join(runtime, ...parts)
    if (!existsSync(source)) continue
    verifyBinaryTarget(readFileSync(join(runtime, ...program.split(paths.sep))), node)
    cpSync(source, join(root, ...parts), { recursive: true, verbatimSymlinks: true })
  }
}

// Both containers accept PNG renditions. Reuse the SDK's locked WASM codec on the staging host.
async function desktopIcon(runtime, source, windows) {
  const supplied = join(runtime, windows ? 'Oneiron.ico' : 'Oneiron.icns')
  if (existsSync(supplied)) return readFileSync(supplied)
  const { PhotonImage, resize, SamplingFilter } = await import('@silvia-odwyer/photon-node')
  const lily = PhotonImage.new_from_byteslice(readFileSync(join(source, 'native/gpui/icons/lily.png')))
  const sizes = windows ? [16, 20, 24, 32, 40, 48, 64, 128, 256] : [16, 32, 64, 128, 256, 512, 1024]
  const images = sizes.map(size => {
    const scaled = resize(lily, size, size, SamplingFilter.Lanczos3)
    const png = scaled.get_bytes()
    scaled.free()
    return png
  })
  lily.free()
  if (windows) {
    const directory = Buffer.alloc(6 + 16 * images.length)
    directory.writeUInt16LE(1, 2)
    directory.writeUInt16LE(images.length, 4)
    let offset = directory.length
    images.forEach((png, index) => {
      const entry = 6 + index * 16
      directory[entry] = directory[entry + 1] = sizes[index] % 256
      directory.writeUInt16LE(1, entry + 4)
      directory.writeUInt16LE(32, entry + 6)
      directory.writeUInt32LE(png.length, entry + 8)
      directory.writeUInt32LE(offset, entry + 12)
      offset += png.length
    })
    return Buffer.concat([directory, ...images])
  }
  const chunk = (type, data) => {
    const header = Buffer.alloc(8)
    header.write(type)
    header.writeUInt32BE(data.length + 8, 4)
    return Buffer.concat([header, data])
  }
  const types = ['icp4', 'icp5', 'icp6', 'ic07', 'ic08', 'ic09', 'ic10']
  const variants = images.map((png, index) => chunk(types[index], png))
  // Retina slots share the corresponding physical-size PNGs.
  for (const [index, image] of [1, 2, 4, 5].entries()) variants.push(chunk(`ic${11 + index}`, images[image]))
  return chunk('icns', Buffer.concat(variants))
}

function windowsPackage(output, root, version, arch, icon, lite) {
  const architecture = arch === 'arm64' ? 'arm64' : 'x64compatible'
  const name = `Oneiron-${version}-windows-${arch}-setup`
  writeFileSync(join(root, 'oneiron.cmd'), '@echo off\r\n"%~dp0node\\node.exe" "%~dp0scripts\\desktop-package\\launch.mjs" %*\r\n')
  // Keep the terminal entry above; launch the Start menu entry without a visible Node console.
  writeFileSync(join(root, 'oneiron.js'), String.raw`var shell = WScript.CreateObject("WScript.Shell");
shell.CurrentDirectory = WScript.ScriptFullName.slice(0, WScript.ScriptFullName.lastIndexOf("\\"));
shell.Run('".\\node\\node.exe" ".\\scripts\\desktop-package\\launch.mjs"', 0, false);
`)
  writeFileSync(join(root, 'Oneiron.ico'), icon)
  // Both builds share Node, npm dependencies and launchers.
  // Select the GPUI executable and its matching Vite graph together.
  const shared = String.raw`Source: "oneiron\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs`
  const assets = join(root, 'runtime-assets/stage2')
  const bots = existsSync(join(assets, 'postgres'))
  const memory = existsSync(join(assets, 'hindsight-facts-v1-dev4'))
  const tasks = []
  const excludes = []
  if (lite) {
    tasks.push('Name: "creation"; Description: "创作工作台 (Creation Workspace)"; Flags: unchecked')
    excludes.push('\\bin', '\\service')
  }
  if (bots) {
    const label = memory ? '智能体运行环境（心智和普通模式）' : '智能体运行环境（仅心智模式）'
    tasks.push(`Name: "bots"; Description: "${label} (Agent Runtime)"; Flags: unchecked`)
    excludes.push('\\runtime-assets')
  }
  const files = [
    ...(tasks.length ? ['[Tasks]', ...tasks, ''] : []),
    '[Files]',
    excludes.length ? `${shared}; Excludes: "${excludes.join(',')}"` : shared
  ]
  if (bots) files.push(String.raw`Source: "oneiron\runtime-assets\*"; DestDir: "{app}\runtime-assets"; Tasks: bots; Flags: ignoreversion recursesubdirs createallsubdirs`)
  if (lite) files.push(String.raw`Source: "oneiron\service\node_modules\*"; DestDir: "{app}\service\node_modules"; Flags: ignoreversion recursesubdirs createallsubdirs
${['lite', 'oneiron'].map(dir => {
    const when = dir === 'lite' ? 'not creation' : 'creation'
    return String.raw`Source: "${dir}\bin\oneiron.exe"; DestDir: "{app}\bin"; Tasks: ${when}; Flags: ignoreversion
Source: "${dir}\service\*.mjs"; DestDir: "{app}\service"; Tasks: ${when}; Flags: ignoreversion`
  }).join('\n')}`)
  const iss = String.raw`[Setup]
AppId=dev.pion.native
AppName=Oneiron
AppVersion=${version}
VersionInfoVersion=${version.split(/[+-]/)[0]}.0
ArchitecturesAllowed=${architecture}
ArchitecturesInstallIn64BitMode=${architecture}
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\oneiron
DisableProgramGroupPage=yes
RestartApplications=no
OutputDir=.
OutputBaseFilename=${name}
SetupIconFile=oneiron\Oneiron.ico
UninstallDisplayIcon={app}\Oneiron.ico

${files.join('\n')}

[Icons]
Name: "{userprograms}\Oneiron"; Filename: "{sys}\wscript.exe"; Parameters: "//nologo //E:JScript ""{app}\oneiron.js"""; WorkingDir: "{app}"; AppUserModelID: "dev.pion.native"; IconFilename: "{app}\Oneiron.ico"
`
  writeFileSync(join(output, 'Oneiron.iss'), (tasks.length ? '\uFEFF' + iss : iss).replaceAll('\n', '\r\n'))
  return { tool: 'ISCC.exe', args: ['Oneiron.iss'], file: `${name}.exe` }
}

function macPackage(root, version, arch, icon, edition) {
  const contents = resolve(root, '../..')
  const bundleVersion = version.split(/[+-]/)[0]
  writeFileSync(join(contents, 'Resources/Oneiron.icns'), icon)
  writeFileSync(join(contents, 'Info.plist'), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>dev.pion.native</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Oneiron</string>
  <key>CFBundleDisplayName</key><string>Oneiron</string>
  <key>CFBundleExecutable</key><string>oneiron-launcher</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${bundleVersion}</string>
  <key>CFBundleVersion</key><string>${bundleVersion}</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleIconFile</key><string>Oneiron.icns</string>
  <key>NSMicrophoneUsageDescription</key><string>在创作工作台录制音轨时使用麦克风。</string>
  <key>NSLocalNetworkUsageDescription</key><string>连接你配置的局域网模型与工具服务。</string>
</dict></plist>
`)
  writeFileSync(join(contents, 'MacOS/oneiron-launcher'), `#!/bin/sh
app="$(/usr/bin/dirname "$0")/../Resources/oneiron"
case "$1" in -psn_*) shift ;; esac
exec "$app/node/bin/node" "$app/scripts/desktop-package/launch.mjs" "$@"
`, { mode: 0o755 })
  return macInstaller(version, arch, edition)
}

function macInstaller(version, arch, edition) {
  const file = `Oneiron-${version}${edition ? '-' + edition : ''}-macos-${arch}.dmg`
  return { tool: '/usr/bin/hdiutil', args: ['create', '-volname', 'Oneiron', '-srcfolder', 'image', '-format', 'UDZO', file], file }
}

export async function stageDesktop({ binary, runtime, output, main, modules, lite, edition }, source = project) {
  const node = validateNodePtyIdentity(json(join(runtime, 'metadata/node-probe.json')))
  if (!['win32', 'darwin'].includes(node.platform) || !nativeNodeSupportsSdk(node.version)) {
    throw new Error('需要 Windows 或 macOS 的 Node ≥ 22.19')
  }
  const windows = node.platform === 'win32'
  binary ??= join(nativeBuildRuntime(source).target, process.env.CARGO_BUILD_TARGET ?? '', 'release',
    windows ? 'oneiron.exe' : 'oneiron')
  const root = join(output, windows ? 'oneiron' : 'image/Oneiron.app/Contents/Resources/oneiron')
  const paths = desktopPaths(root, node.platform)
  const nodeFile = desktopPaths(runtime, node.platform).node
  const nodeBytes = readFileSync(nodeFile)
  verifyBinaryTarget(nodeBytes, node)
  if (sha256(nodeBytes) !== node.sha256) throw new Error('Node 与 node-probe.json 不匹配')
  verifyBinaryTarget(readFileSync(binary), node)
  const app = json(join(source, 'package.json'))
  const sdk = '@earendil-works/pi-coding-agent'
  modules ??= join(source, 'node_modules')
  await checkSdkPatch(join(modules, sdk), app.dependencies[sdk])
  mkdirSync(output)
  copy(binary, paths.executable, true)
  copyNode(nodeFile, paths.node, windows)
  copy(join(runtime, 'node/LICENSE'), join(root, 'node/LICENSE'))
  for (const name of ['package.json', 'LICENSE', 'scripts/native-dev-runtime.mjs', 'scripts/desktop-package/launch.mjs', 'native/gpui/fonts/OFL.txt']) {
    copy(join(source, name), join(root, name))
  }
  cpSync(join(source, 'native/licenses'), join(root, 'native/licenses'), { recursive: true })
  for (const platform of windows ? ['windows'] : ['macos', 'apple']) {
    for (const file of ['NOTICE', 'LICENSE-APACHE']) {
      copy(join(source, 'native', 'gpui-' + platform, file), join(root, 'native/licenses', 'gpui-' + platform, file))
    }
  }
  await copyService(main ?? join(source, 'out/main'), paths.service)
  const packages = copyDependencies(json(join(source, 'package-lock.json')).packages, modules, paths.service, node)
  const rust = join(runtime, 'metadata/rust-licenses.txt')
  if (existsSync(rust)) copy(rust, join(root, 'native/licenses/target-rust.txt'))
  writeFileSync(join(root, 'native/licenses/target-node.json'), JSON.stringify({ node, packages }, null, 2) + '\n')
  if (!edition) copyBotAssets(runtime, root, node)
  const icon = await desktopIcon(runtime, source, windows)
  if (windows && lite) {
    const base = desktopPaths(lite, node.platform)
    const dest = desktopPaths(join(output, 'lite'), node.platform)
    verifyBinaryTarget(readFileSync(base.executable), node)
    copy(base.executable, dest.executable, true)
    await copyService(base.service, dest.service)
  }
  const installer = windows ? windowsPackage(output, root, app.version, node.arch, icon, lite)
    : macPackage(root, app.version, node.arch, icon, edition)
  return { root, platform: node.platform, arch: node.arch, version: app.version, installer, release: 'blocked' }
}

// Emit the smaller image before adding the prepared runtime to the same app.
export function* desktopInstallers({ root, version, platform, arch, installer }, runtime, edition) {
  yield installer
  if (platform !== 'darwin' || !edition) return
  const assets = botRuntimeAssets(runtime, platform)
  if (!existsSync(assets.initdb) || !existsSync(assets.python) || !existsSync(assets.entry)) return
  copyBotAssets(runtime, root, { platform, arch })
  yield macInstaller(version, arch, edition === 'lite' ? 'agent' : 'full')
}

export async function runDesktopPackage(args, source = project) {
  const path = { type: 'string' }
  const { values } = parseArgs({ args, options: { binary: path, runtime: path, output: path, main: path, modules: path, lite: path,
    edition: { type: 'string' }, installer: { type: 'boolean' }, help: { type: 'boolean', short: 'h' } } })
  if (values.help) return console.log(usage)
  if (!values.runtime || !values.output) throw new Error(usage)
  const { edition, installer: build, ...paths } = values
  const options = Object.fromEntries(Object.entries(paths).map(([key, value]) => [key, resolve(value)]))
  if (edition !== undefined && !['lite', 'creation'].includes(edition)) throw new Error(usage)
  const staged = await stageDesktop({ ...options, edition }, source)
  const { root, platform } = staged
  console.log(`本机装配：${root}`)
  if (build) {
    if (process.platform !== platform) throw new Error('生成安装介质需在目标系统执行')
    if (platform === 'darwin') symlinkSync('/Applications', join(options.output, 'image/Applications'))
    for (const { tool, args, file } of desktopInstallers(staged, options.runtime, edition)) {
      execFileSync(tool, args, { cwd: options.output, stdio: 'inherit' })
      console.log(`本机安装介质：${join(options.output, file)}`)
    }
  }
}

if (import.meta.main ?? (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename)) {
  await runDesktopPackage(process.argv.slice(2)).catch(error => {
    console.error(`[Oneiron] ${error.message}`)
    process.exitCode = 1
  })
}
