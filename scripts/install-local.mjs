// Linux user installation from this checkout. P7 candidate maintenance remains separate.
import { spawnSync } from 'node:child_process'
import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync,
  renameSync, rmSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { basename, dirname, isAbsolute, join } from 'node:path'
import { checkSdkPatch } from './apply-sdk-patches.mjs'
import { buildNativeArtifacts, nativeBuildOptions } from './build-native.mjs'
import { nativeBotRuntimeRoot } from './native-dev-runtime.mjs'

const root = dirname(import.meta.dirname)
const json = path => JSON.parse(readFileSync(path, 'utf8'))
const app = json(join(root, 'package.json'))
const usage = `用法：bash scripts/install-local.sh [--with-creation | --without-creation] [--binary GPUI可执行文件绝对路径]
按 package.json 当前版本离线构建并替换本机 Oneiron，保留用户配置，旧程序无备份。
默认包含创作（--with-creation），--without-creation 安装基础版。
--binary 原样复用已有 GPUI 程序，只重建 Node 后端。请按该程序的编译选项选择版本，基础版须加 --without-creation。`

// Copy packages at their locked locations, including nested dependencies. Each nested
// node_modules is populated by its own lock entries, never by copying the entire tree.
function copyRuntimePackages(service, botRoot) {
  const { packages } = json(join(root, 'package-lock.json'))
  // Only pg and its locked dependencies can also live beside the prepared Bot runtime.
  const pg = new Set(['node_modules/pg'])
  for (const path of pg) {
    for (const name of Object.keys(packages[path]?.dependencies ?? {})) pg.add(`node_modules/${name}`)
  }
  for (const [path, pkg] of Object.entries(packages)) {
    if (!path || pkg.dev) continue
    let source = join(root, path)
    if (botRoot && pg.has(path) && !existsSync(source)) source = join(botRoot, path)
    if (pkg.optional && !existsSync(source)) continue
    if (json(join(source, 'package.json')).version !== pkg.version) {
      throw new Error(`${path} 与锁文件版本不同，请在当前工作树运行 npm ci`)
    }
    cpSync(source, join(service, path), { recursive: true, filter: file => basename(file) !== 'node_modules' })
  }
}

async function prepare(stage, options) {
  const next = join(stage, 'app')
  const service = join(next, 'service')
  await checkSdkPatch(join(root, 'node_modules/@earendil-works/pi-coding-agent'), app.dependencies['@earendil-works/pi-coding-agent'])
  const { executable } = await buildNativeArtifacts(root, stage, options)
  mkdirSync(next)
  renameSync(join(stage, 'main'), service)
  const copy = (source, name) => {
    const dest = join(next, name)
    mkdirSync(dirname(dest), { recursive: true })
    copyFileSync(source, dest)
  }
  copy(executable, 'bin/oneiron')
  copy(process.execPath, 'node/bin/node')
  const nodeLicense = join(dirname(process.execPath), '../LICENSE')
  if (existsSync(nodeLicense)) copy(nodeLicense, 'node/LICENSE')
  else if (process.execPath === '/usr/bin/node' && existsSync('/usr/share/licenses/nodejs/LICENSE')) {
    copy('/usr/share/licenses/nodejs/LICENSE', 'node/LICENSE')
  }
  for (const file of ['package.json', 'LICENSE', 'scripts/launch-local.mjs', 'scripts/native-dev-runtime.mjs', 'native/gpui/fonts/OFL.txt']) {
    copy(join(root, file), file)
  }
  cpSync(join(root, 'native/licenses'), join(next, 'native/licenses'), { recursive: true })
  copy(join(root, 'native/gpui/icons/lily.png'), 'lily.png')
  const botRoot = nativeBotRuntimeRoot(root)
  copyRuntimePackages(service, botRoot)
  if (botRoot) {
    for (const name of ['postgres', 'hindsight-facts-v1-dev4']) {
      const path = join('runtime-assets/stage2', name)
      if (name === 'postgres' || existsSync(join(botRoot, path))) {
        cpSync(join(botRoot, path), join(next, path), { recursive: true, verbatimSymlinks: true })
      }
    }
  } else {
    console.warn('[Oneiron] 缺少智能体运行包。创建或打开智能体前，请设置 PION_BOT_RUNTIME_ROOT。')
  }
  return next
}

const binding = directory => `APP_DIR='${directory.replaceAll("'", "'\\''")}'`
const desktopString = value => value.replaceAll('\\', '\\\\').replaceAll('\n', '\\n').replaceAll('\r', '\\r').replaceAll('\t', '\\t')
function registerDesktop(data, launcher, icon) {
  const menus = join(data, 'applications')
  mkdirSync(menus, { recursive: true })
  // GIO checks the first executable before expanding %% field escapes.
  const quoted = launcher.replace(/[\\"$`]/g, '\\$&').replaceAll('%', '%%')
  const exec = /^[\w./-]+$/.test(launcher) ? launcher : `/usr/bin/env "${quoted}"`
  const entry = `[Desktop Entry]
Type=Application
Name=Oneiron
GenericName=AI Coding Workbench
Comment=GPUI desktop client for the Pi coding agent
Comment[zh_CN]=基于 GPUI 的 Pi 编程助手桌面客户端
Exec=${desktopString(exec)}
Icon=${desktopString(icon)}
Terminal=false
Categories=Development;
Keywords=ai;coding;agent;pi;oneiron;gpui;
StartupWMClass=dev.pion.native
`
  writeFileSync(join(menus, 'oneiron.desktop'), entry)
  const legacy = join(menus, 'pion.desktop')
  if (existsSync(legacy)) writeFileSync(legacy, entry + 'NoDisplay=true\n')
  // Match the Wayland app_id without adding a second menu item.
  writeFileSync(join(menus, 'dev.pion.native.desktop'), entry + 'NoDisplay=true\n')
  spawnSync('update-desktop-database', [menus], { stdio: 'inherit' })
}

async function install(options) {
  if (process.platform !== 'linux') throw new Error('本机安装适用于 Linux Wayland')
  const home = homedir()
  const xdg = process.env.XDG_DATA_HOME
  const data = xdg && isAbsolute(xdg) ? xdg : join(home, '.local/share')
  const versions = join(data, 'oneiron/versions')
  const launcher = join(home, '.local/bin/oneiron')
  mkdirSync(versions, { recursive: true })
  const installed = realpathSync(versions)
  const dest = join(installed, app.version)
  const stage = mkdtempSync(join(installed, '.install-'))
  try {
    console.log(`[Oneiron] 准备 ${app.version}（${options.creation ? '含创作' : '基础版'}）…`)
    const next = await prepare(stage, options)
    mkdirSync(dirname(launcher), { recursive: true })
    const previous = existsSync(launcher) ? readFileSync(launcher, 'utf8').split('\n') : []
    // Only retire the version bound by the previous local launcher.
    const active = readdirSync(installed).map(name => join(installed, name)).find(dir => previous.includes(binding(dir)))
    const retired = join(stage, 'retired')
    if (active === dest) renameSync(dest, retired)
    try { renameSync(next, dest) } catch (error) {
      if (active === dest) renameSync(retired, dest)
      throw error
    }
    const launch = 'exec "$APP_DIR/node/bin/node" "$APP_DIR/scripts/launch-local.mjs" "$@"\n'
    const script = `#!/bin/sh\n${binding(dest)}\n${launch}`
    const temp = `${launcher}.${process.pid}`
    writeFileSync(temp, script, { mode: 0o755 })
    renameSync(temp, launcher)
    const icon = join(dest, 'lily.png')
    copyFileSync(icon, join(data, 'oneiron/icon.png'))
    registerDesktop(data, launcher, icon)
    const legacy = join(home, '.local/bin/pion')
    if (existsSync(legacy)) {
      const old = readFileSync(legacy, 'utf8')
      if (old.startsWith("#!/bin/sh\nAPP_DIR='") && old.endsWith(`'\n${launch}`)) rmSync(legacy)
    }
    if (active && active !== dest) rmSync(active, { recursive: true })
    console.log(`[Oneiron] ${app.version} 已安装到 ${dest}。从应用菜单或 ${launcher} 启动。`)
  } finally {
    rmSync(stage, { recursive: true, force: true })
  }
}

const args = process.argv.slice(2).filter(arg => arg !== '--no-bump')
try {
  if (args.length === 1 && ['--help', '-h'].includes(args[0])) console.log(usage)
  else await install(nativeBuildOptions(args, { install: true }))
} catch (error) {
  console.error(`[Oneiron] 安装失败：${error.message}`)
  process.exitCode = 1
}
