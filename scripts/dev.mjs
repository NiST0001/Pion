#!/usr/bin/env node
// npm entry. Keep the existing Unix launcher wherever the shell supports its arrays and mapfile -d.
import { spawnSync } from 'node:child_process'
import { accessSync, constants, existsSync, lstatSync } from 'node:fs'
import { isAbsolute, join, relative } from 'node:path'
import { createInterface } from 'node:readline'
import { pathToFileURL } from 'node:url'

const root = join(import.meta.dirname, '..')
const args = process.argv.slice(2)
process.chdir(root)
function supportsDevSh() {
  if (process.platform === 'win32' || !process.execve) return false
  if (process.platform !== 'darwin') return true
  return spawnSync('bash', ['-c', '(( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404 ))']).status === 0
}
if (supportsDevSh()) {
  process.execve('/usr/bin/env', ['env', 'bash', './dev.sh', ...args], process.env)
}

// Windows and stock macOS Bash 3.2: use Node directly. Git is needed only for --branch.
function git(cwd, argv, failure) {
  const { error, status, stdout } = spawnSync('git', argv, { cwd, encoding: 'utf8', windowsHide: true, maxBuffer: Infinity })
  if (error) throw error
  if (status !== 0) throw new Error(failure)
  return stdout.replace(/\r?\n$/, '')
}

async function pickBranch(trees) {
  const list = git(root, ['for-each-ref', '--sort=-committerdate', '--format=%(refname)%09%(committerdate:relative)', 'refs/heads'], '读取本地分支列表失败')
  if (!list) throw new Error('没有可选择的本地分支')
  const branches = list.split(/\r?\n/).map(line => line.split('\t'))
  console.log('[dev] 本地分支（按最近提交排序）:')
  for (const [index, [ref, date]] of branches.entries()) {
    const path = trees.get(ref)
    const mark = !path ? '（无可用工作树）' : relative(root, path) ? `→ worktree: ${JSON.stringify(path)}` : '← 当前'
    console.log(`  ${index + 1}) ${ref.slice('refs/heads/'.length)}（${date}） ${mark}`)
  }
  const input = createInterface({ input: process.stdin, output: process.stdout, prompt: '   0) 取消\n[dev] 请输入编号: ' })
  input.prompt()
  for await (const line of input) {
    const choice = line.trim().replace(/^0+/, '')
    if (!choice || /^q$/i.test(choice)) break
    if (!/^\d+$/.test(choice) || Number(choice) > branches.length) throw new Error(`无效编号: ${choice}`)
    return branches[Number(choice) - 1][0].slice('refs/heads/'.length)
  }
  throw new Error('已取消')
}

async function worktree(branch) {
  if (!branch && !process.stdin.isTTY) throw new Error('非交互终端，请使用: npm run dev -- --branch <分支名>')
  const repository = cwd => git(cwd, ['rev-parse', '--path-format=absolute', '--git-common-dir', '--is-inside-work-tree'], '无法读取 Git 工作树')
  const repo = repository(root)
  if (!repo.endsWith('\ntrue')) throw new Error('请在 Git 工作树使用 --branch')
  const trees = new Map()
  const listing = git(root, ['worktree', 'list', '--porcelain', '-z'], '读取 Git 工作树列表失败')
  for (const record of listing.split('\0\0')) {
    const [path, ...fields] = record.split('\0')
    const ref = fields.find(field => field.startsWith('branch refs/heads/'))?.slice('branch '.length)
    if (ref) trees.set(ref, trees.has(ref) ? undefined : path.slice('worktree '.length))
  }
  branch ||= await pickBranch(trees)
  const ref = `refs/heads/${branch}`
  git(root, ['show-ref', '--verify', '--quiet', '--', ref], `本地分支不存在: ${branch}`)
  const path = trees.get(ref)
  if (!path) throw new Error(`分支 ${branch} 没有唯一的已检出工作树，请先准备工作树`)
  if (!existsSync(join(path, '.git')) || repository(path) !== repo) throw new Error(`目标目录已不属于此仓库: ${path}`)
  const moved = `目标工作树已不在分支 ${branch}: ${path}`
  if (git(path, ['symbolic-ref', '--quiet', 'HEAD'], moved) !== ref) throw new Error(moved)
  console.log(`[dev] ${branch} 已检出于 worktree: ${JSON.stringify(path)}`)
  return path
}

async function main() {
  let branch
  const native = []
  for (let i = 0; i < args.length; i++) {
    const arg = args[i]
    if (arg === '--native') continue
    if (arg === '-h' || arg === '--help') {
      console.log('用法: npm run dev -- [--native] [--binary 绝对路径] [--probe-only] [-b|--branch [本地分支名]]')
      return
    }
    if (arg === '-b' || arg === '--branch' || arg.startsWith('--branch=')) {
      if (branch !== undefined) throw new Error('只能指定一次 --branch')
      if (arg.startsWith('--branch=')) branch = arg.slice('--branch='.length)
      else branch = args[i + 1] === undefined || args[i + 1].startsWith('-') ? null : args[++i]
      if (branch === '') throw new Error('--branch 需要分支名')
    } else if (arg === '--binary') {
      if (!isAbsolute(args[++i] ?? '')) throw new Error('--binary 需要绝对路径')
      native.push(arg, args[i])
    } else if (arg === '--probe-only') native.push(arg)
    else if (['--x11', '--debug-port', '--reset'].includes(arg)) throw new Error(`GPUI 启动器已移除 Electron 参数: ${arg}`)
    else throw new Error(`未知参数: ${arg}（使用 --help 查看用法）`)
  }
  if (branch !== undefined) process.chdir(await worktree(branch))
  const entry = 'scripts/dev-native.mjs'
  for (const dir of ['scripts', 'native', 'native/gpui']) {
    if (!lstatSync(dir, { throwIfNoEntry: false })?.isDirectory()) throw new Error(`所选工作树尚无原生开发入口: ${process.cwd()}`)
  }
  for (const file of [entry, 'native/gpui/Cargo.toml']) {
    if (!lstatSync(file, { throwIfNoEntry: false })?.isFile()) throw new Error(`所选工作树尚无原生开发入口或入口不可用: ${file}`)
    accessSync(file, constants.R_OK)
  }
  if (process.env.ELECTRON_ARGS) throw new Error('GPUI 启动器已移除 ELECTRON_ARGS')
  process.env.NODE_ENV = 'development'
  process.argv = [process.execPath, join(process.cwd(), entry), ...native]
  await import(pathToFileURL(process.argv[1]))
}

await main().catch(error => {
  console.error(`[dev] ${error.message}`)
  process.exitCode = 1
})
