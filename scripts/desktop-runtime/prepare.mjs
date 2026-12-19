// Collect prepared files only. Target programs are never invoked.
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { parseArgs } from 'node:util'
import { botRuntimeAssets } from '../../src/main/postgres/assets.ts'
import { validateNodePtyIdentity } from '../native-node-pty.mjs'
import { verifyBinaryTarget } from '../native-package.mjs'
import { desktopDev4 } from './dev4.mjs'

const usage = `node scripts/desktop-runtime/prepare.mjs --runtime TARGET_ROOT --postgres PG_DIR [--hindsight DEV4_DIR]
目标取 TARGET_ROOT/metadata/node-probe.json，写入新的 TARGET_ROOT/runtime-assets/stage2。`

function binary(file, node) {
  const bytes = readFileSync(file)
  try { verifyBinaryTarget(bytes, node) }
  catch (error) { throw new Error(`${file}: ${error.message}`) }
}

// Preserve the prepared PostgreSQL prefix, including macOS builds with a nested pkglibdir/sharedir.
function pgFile(root, names) {
  for (const dir of ['', ...readdirSync(root).filter(name => /^postgresql(?:@\d+)?$/.test(name))]) {
    for (const name of names) {
      const path = join(root, dir, name)
      if (statSync(path, { throwIfNoEntry: false })?.isFile()) return path
    }
  }
  throw new Error(`${root} 缺少 ${names.join(' 或 ')}`)
}

function checkExtensions(postgres, node, hindsight) {
  const share = dirname(pgFile(join(postgres, 'share'), ['postgres.bki']))
  const controls = join(share, 'extension')
  const scripts = readdirSync(controls)
  const suffixes = node.platform === 'win32' ? ['.dll'] : ['.so', '.dylib']
  // dev4's run_owned_migrations requires these exact CREATE EXTENSION versions.
  const extensions = { vector: '0.8.7', ...(hindsight && { pg_trgm: '1.6', btree_gin: '1.3' }) }
  for (const [name, version] of Object.entries(extensions)) {
    binary(pgFile(join(postgres, 'lib'), suffixes.map(suffix => name + suffix)), node)
    const control = join(controls, `${name}.control`)
    const defaultVersion = readFileSync(control, 'utf8').match(/^\s*default_version\s*=\s*'([^']+)'/m)?.[1]
    if (hindsight && defaultVersion !== version) throw new Error(`Hindsight dev4 需要 ${control} 的 default_version 为 ${version}`)
    // A chain of upgrade scripts alone cannot install an extension into a new cluster.
    const install = new RegExp(`^${name}--[0-9.]+\\.sql$`)
    if (!scripts.some(file => install.test(file) && statSync(join(controls, file)).isFile())) {
      throw new Error(`${controls} 缺少 ${name}--版本.sql 安装脚本`)
    }
  }
}

function collect(source, dest, parts) {
  for (const part of [...parts, 'licenses', 'manifest.json', 'LICENSE', 'COPYRIGHT', 'NOTICE']) {
    const file = join(source, part)
    if (existsSync(file)) cpSync(file, join(dest, part), { recursive: true, verbatimSymlinks: true })
  }
}

export function stageDesktopRuntime({ runtime, postgres, hindsight }) {
  if (!runtime || !postgres || hindsight === '') throw new Error(usage)
  const probe = readFileSync(join(runtime, 'metadata/node-probe.json'), 'utf8')
  const node = validateNodePtyIdentity(JSON.parse(probe.replace(/^\uFEFF/, '')))
  if (!['win32', 'darwin'].includes(node.platform)) throw new Error('需要 Windows 或 macOS 目标')

  // The target and the staging host may use different separators.
  const { paths, bin, initdb, pg_ctl, postgres: server, python, entry } = botRuntimeAssets('', node.platform)
  const staged = path => join(runtime, ...path.split(paths.sep))
  const pg = dirname(staged(bin))
  const dev4 = dirname(dirname(staged(entry)))
  for (const file of [initdb, pg_ctl, server]) binary(join(postgres, relative(pg, staged(file))), node)
  checkExtensions(postgres, node, hindsight)
  let overlay
  if (hindsight) {
    binary(join(hindsight, relative(dev4, staged(python))), node)
    for (const file of ['service/pion_rpc.py', 'service/pion_runtime.py', 'service/pion_migrations.py',
      'python-packages/hindsight_api/__init__.py', 'python-packages/hindsight_api/alembic/env.py']) {
      if (!statSync(join(hindsight, file)).isFile()) throw new Error(`缺少 ${file}`)
    }
    const packages = join(hindsight, 'python-packages')
    for (const path of readdirSync(packages, { recursive: true })) {
      if (/\.(?:pyd|so|dylib|dll)$/i.test(path)) binary(join(packages, path), node)
    }
    overlay = desktopDev4(join(hindsight, 'service'), node.platform)
  }

  const stage = dirname(pg)
  mkdirSync(dirname(stage), { recursive: true })
  mkdirSync(stage)
  collect(postgres, pg, ['bin', 'lib', 'share'])
  if (hindsight) {
    collect(hindsight, dev4, ['python', 'python-packages', 'service'])
    const desktop = dirname(staged(entry))
    mkdirSync(desktop)
    for (const [file, code] of Object.entries(overlay)) writeFileSync(join(desktop, file), code)
  }
  return { stage, platform: node.platform, arch: node.arch }
}

if (import.meta.main) {
  try {
    const path = { type: 'string' }
    const { values } = parseArgs({ options: { runtime: path, postgres: path, hindsight: path, help: { type: 'boolean', short: 'h' } } })
    if (values.help) console.log(usage)
    else {
      const { stage, platform, arch } = stageDesktopRuntime(values)
      console.log(`智能体运行包（${platform}-${arch}）：${stage}`)
    }
  } catch (error) {
    console.error(`[Oneiron] ${error.message}`)
    process.exitCode = 1
  }
}
