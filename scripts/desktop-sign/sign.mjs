// Signing is separate from assembly and distribution. A plan never invokes a platform tool.
import { execFileSync } from 'node:child_process'
import { closeSync, existsSync, openSync, readdirSync, readSync, statSync } from 'node:fs'
import { extname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { desktopPaths } from '../desktop-package/launch.mjs'

const usage = `node scripts/desktop-sign/sign.mjs (--stage OUTPUT_DIR | --media SETUP.exe|IMAGE.dmg)
  [--identity NAME] [--timestamp RFC3161_URL] [--execute]
node scripts/desktop-sign/sign.mjs --media IMAGE.dmg (--notarize --keychain-profile NAME | --staple) [--execute]
默认只列计划。--execute 原地签名并请求时间戳；--notarize --execute 会上传整个 DMG 到 Apple。`
const codesign = '/usr/bin/codesign'
const xcrun = '/usr/bin/xcrun'
const verify = (file, deep = false) => [codesign, '--verify', '--strict', '--verbose=2', ...(deep ? ['--deep'] : []), file]

function header(path) {
  const bytes = Buffer.alloc(8)
  const fd = openSync(path, 'r')
  try { readSync(fd, bytes) } finally { closeSync(fd) }
  return bytes
}

// Executables may have no suffix (spawn-helper, postgres, Python). Visit bundles inside out.
function* macCode(root) {
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    const path = join(root, entry.name)
    if (entry.isDirectory()) {
      yield* macCode(path)
      if (/\.(framework|app|appex|xpc)$/i.test(entry.name)) yield path
    } else if (entry.isFile() && (!extname(entry.name) || /\.(node|dylib|so(\.\d+)*|bundle)$/i.test(entry.name) || (statSync(path).mode & 0o111))) {
      const bytes = header(path)
      if (bytes.readUInt32LE() === 0xfeedfacf || [0xcafebabe, 0xcafebabf].includes(bytes.readUInt32BE())) yield path
    }
  }
}

function macStage(stage, sign) {
  const app = join(stage, 'image/Oneiron.app')
  const root = join(app, 'Contents/Resources/oneiron')
  const { executable, node } = desktopPaths(root, 'darwin')
  const launcher = join(app, 'Contents/MacOS/oneiron-launcher')
  const commands = []
  if (header(launcher).toString('ascii', 0, 2) === '#!') {
    const arch = { 0x01000007: 'x86_64', 0x0100000c: 'arm64' }[header(executable).readUInt32LE(4)]
    if (!arch) throw new Error('需要 desktop-package 的单架构 macOS 程序')
    commands.push([xcrun, 'clang', '-arch', arch, '-framework', 'Foundation', join(import.meta.dirname, 'launcher.m'), '-o', launcher])
  }
  for (const file of [...macCode(root), executable, app]) {
    const entitlements = file === node ? ['--entitlements', join(import.meta.dirname, 'node.entitlements.plist')] : []
    commands.push([...sign, '--options', 'runtime', ...entitlements, file], verify(file, file === app))
  }
  return commands
}

function signingPlan(args) {
  const text = { type: 'string' }, flag = { type: 'boolean' }
  const { values: v } = parseArgs({ args, options: { stage: text, media: text, identity: text, timestamp: text,
    notarize: flag, 'keychain-profile': text, staple: flag, execute: flag } })
  if (!!v.stage === !!v.media) throw new Error(usage)
  const target = resolve(v.stage || v.media)
  const windows = v.stage ? existsSync(join(target, 'Oneiron.iss')) : extname(target).toLowerCase() === '.exe'
  const dmg = v.media && extname(target).toLowerCase() === '.dmg'
  if (v.media && ((!windows && !dmg) || !statSync(target).isFile())) throw new Error(usage)
  const plan = { platform: windows ? 'win32' : 'darwin', dryRun: !v.execute, release: 'blocked', commands: [] }
  const { commands } = plan
  if (v.notarize || v.staple) {
    if (!dmg || (v.notarize && v.staple) || v.identity || v.timestamp || (v.staple && v['keychain-profile'])) throw new Error(usage)
    commands.push(verify(target))
    if (v.notarize) {
      const profile = v['keychain-profile']?.trim()
      if (v.execute && !profile) throw new Error('提交公证需 --keychain-profile 名称')
      commands.push([xcrun, 'notarytool', 'submit', target, '--keychain-profile', profile || '<profile>', '--wait', '--output-format', 'json'])
    }
    commands.push([xcrun, 'stapler', 'staple', target], [xcrun, 'stapler', 'validate', target])
    return plan
  }
  const identity = v.identity?.trim()
  if (v['keychain-profile'] || (v.execute && !identity)) throw new Error(usage)
  if (windows) {
    if (v.execute && !v.timestamp?.trim()) throw new Error('Authenticode 需 --timestamp RFC3161_URL')
    const files = v.media ? [target] : []
    if (v.stage) {
      const bin = join(target, 'oneiron/bin')
      for (const entry of readdirSync(bin, { withFileTypes: true })) {
        if (entry.isFile() && /\.(exe|dll)$/i.test(entry.name)) files.push(join(bin, entry.name))
      }
      if (!files.includes(desktopPaths(join(target, 'oneiron'), 'win32').executable)) throw new Error('缺少 Windows 主程序')
    }
    for (const file of files) {
      commands.push(['signtool.exe', 'sign', '/s', 'My', '/n', identity || '<subject>', '/fd', 'SHA256', '/tr', v.timestamp || '<RFC3161_URL>', '/td', 'SHA256', file],
        ['signtool.exe', 'verify', '/pa', '/all', '/v', file])
    }
  } else {
    if (v.timestamp || (identity && !/^Developer ID Application: .+/.test(identity))) throw new Error('请使用 Developer ID Application 签名身份')
    const sign = [codesign, '--force', '--timestamp', '--sign', identity || 'Developer ID Application: <name>']
    if (v.media) commands.push([...sign, target], verify(target))
    else commands.push(...macStage(target, sign))
  }
  return plan
}

export function runDesktopSign(args, { platform = process.platform, run = execFileSync } = {}) {
  const plan = signingPlan(args)
  if (plan.dryRun) return plan
  if (plan.platform !== platform) throw new Error('签名与公证需在目标系统执行')
  for (const [tool, ...argv] of plan.commands) {
    if (argv[0] === 'notarytool') {
      const { id, status } = JSON.parse(run(tool, argv, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }))
      if (status !== 'Accepted') throw new Error(`Apple 公证 ${id}: ${status}`)
      plan.notarization = { id, status }
    } else run(tool, argv, { stdio: 'inherit' })
  }
  return plan
}

if (import.meta.main) {
  try {
    const args = process.argv.slice(2)
    if (args.includes('--help') || args.includes('-h')) console.log(usage)
    else console.log(JSON.stringify(runDesktopSign(args), null, 2))
  } catch (error) {
    console.error(`[Oneiron] ${error.message}`)
    process.exitCode = 1
  }
}
