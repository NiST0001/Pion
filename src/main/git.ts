/**
 * Git worktree / 分支操作。
 *
 * 独立于 AgentBridge 的纯 Git 逻辑：列出项目全部分支 worktree、
 * 创建新分支 worktree（位于主项目内 .pion-worktrees/ 目录）。
 */
import { gitExecutable } from './external-tools'
import { execFile } from 'node:child_process'
import { constants, existsSync, type BigIntStats } from 'node:fs'
import { lstat, mkdir, open, realpath, type FileHandle } from 'node:fs/promises'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import { promisify } from 'node:util'
import type { BranchInfo } from '../shared/types'
import { getReadonlyGitRunner, runGitBuffer, withReadonlyGitRunner, type ReadonlyGitRunner } from './git/process'

/** Original helpers remain legacy by default. Native composition owns all receipts. */
export interface NativeWorktreeHooks {
  expectedHead: string
  beforeFirstWrite(): Promise<void>
  beforeEachWrite(): Promise<void>
  assertExpectedHead(): Promise<void>
  opened(file: FileHandle): void
  closed(file: FileHandle): void
  unknownClose(file: FileHandle, error: unknown): never
}
export const withScopedWorktreeRunner = <T>(runner: ReadonlyGitRunner, operation: () => T): T =>
  withReadonlyGitRunner(runner, operation)

async function beforeWorktreeWrite(hooks?: NativeWorktreeHooks): Promise<void> {
  if (!hooks) return
  await hooks.beforeFirstWrite()
  await hooks.assertExpectedHead()
  await hooks.beforeEachWrite()
}

const execFileAsync = promisify(execFile)
// Strip only Git's line terminator, not whitespace belonging to the path.
const gitPathLineEnding = process.platform === 'win32' ? /\r?\n$/ : /\n$/

interface RunGitOptions {
  env?: NodeJS.ProcessEnv
  timeout?: number
  input?: string
  /** Keep exact stdout bytes represented as UTF-8 text (needed for NUL-delimited paths). */
  trim?: boolean
}

export async function runGit(
  cwd: string,
  args: string[],
  options: RunGitOptions = {}
): Promise<string> {
  const scoped = getReadonlyGitRunner()
  if (scoped) {
    const output = (await scoped(cwd, args, { input: options.input, env: options.env, timeoutMs: options.timeout })).toString('utf8')
    return options.trim === false ? output : output.trim()
  }
  const pending = execFileAsync(gitExecutable(), ['-C', cwd, ...args], {
    encoding: 'utf8',
    maxBuffer: Infinity,
    env: options.env,
    timeout: options.timeout
  })
  let inputError: Error | undefined
  if (options.input !== undefined) {
    const stdin = pending.child.stdin
    if (stdin) {
      stdin.on('error', (error: Error) => { inputError = error })
      stdin.end(options.input)
    } else {
      inputError = new Error('无法向 Git 传递提交范围')
    }
  }
  // An input failure must not release callers before the actual command settles.
  const { stdout } = await pending
  if (inputError) throw inputError
  const output = String(stdout)
  return options.trim === false ? output : output.trim()
}

interface GitWorktreeRecord {
  path: string
  branch?: string
  prunable?: boolean
  locked?: boolean
}

export function parseGitWorktrees(output: string, includeStale = false): GitWorktreeRecord[] {
  const records: GitWorktreeRecord[] = []
  let current: GitWorktreeRecord | null = null
  // -z keeps paths literal, including embedded newlines and quotes. Retain LF
  // parsing for existing callers supplying non-NUL porcelain.
  for (const line of output.includes('\0') ? output.split('\0') : output.split(/\r?\n/)) {
    if (line.startsWith('worktree ')) {
      if (current) records.push(current)
      current = { path: line.slice('worktree '.length) }
    } else if (current && line.startsWith('branch ')) {
      current.branch = line.slice('branch '.length).replace(/^refs\/heads\//, '')
    } else if (current && /^prunable(?: |$)/.test(line)) {
      current.prunable = true
    } else if (current && /^locked(?: |$)/.test(line)) {
      current.locked = true
    }
  }
  if (current) records.push(current)
  // Git retains the old absolute gitdir after an external move. A lock
  // suppresses Git's prunable flag, even when the checkout is gone.
  return includeStale ? records : records.filter((row, index) =>
    index === 0 || (!row.prunable && (!row.locked || existsSync(join(row.path, '.git')))))
}

/** List every worktree of the project as a branch entry (main worktree first). */
export async function listBranchInfos(cwd: string): Promise<BranchInfo[]> {
  const requestedCwd = resolve(cwd)
  try {
    const root = resolve((await runGit(requestedCwd, ['rev-parse', '--show-toplevel'], { trim: false })).replace(gitPathLineEnding, ''))
    const records = parseGitWorktrees(await runGit(root, ['worktree', 'list', '--porcelain', '-z'], { trim: false }))
    // `rev-parse --show-toplevel` points at the requested linked worktree.
    // `git worktree list` is ordered with the primary worktree first, so use
    // that record to keep isMain stable when callers start from a branch cwd.
    const mainRecord = records[0]
    const mainCwd = mainRecord ? resolve(mainRecord.path) : root
    const currentBranch = mainRecord?.branch ?? await runGit(mainCwd, ['branch', '--show-current']).catch(() => '')
    const branches = records.map((record) => {
      const worktreeCwd = resolve(record.path)
      const isMain = worktreeCwd === mainCwd
      const gitBranch = record.branch ?? (isMain ? currentBranch : undefined)
      return {
        name: isMain ? (gitBranch || 'main') : (gitBranch || basename(worktreeCwd)),
        cwd: worktreeCwd,
        gitBranch: gitBranch || undefined,
        isMain
      }
    })
    if (branches.some((branch) => branch.isMain)) return branches
    return [{ name: currentBranch || 'main', cwd: root, gitBranch: currentBranch || undefined, isMain: true }]
  } catch {
    return [{ name: 'main', cwd: requestedCwd, isMain: true }]
  }
}

/** Facts from this lookup only; null means the exact cwd is outside the registry. */
export type ProjectWorktreeRegistry = { output: string } | { error: unknown } | null
export type ProjectWorktreeObserver = (projectCwd: string, registry: ProjectWorktreeRegistry) => void

/** Project identity only; never use this to replace a backend's working directory. */
export async function canonicalProjectCwd(cwd: string, observe?: ProjectWorktreeObserver): Promise<string> {
  let projectCwd = cwd
  let registry: ProjectWorktreeRegistry
  try {
    // The registry already identifies both the primary and linked worktrees.
    // An ordinary subdirectory has no matching registry entry and stays exact.
    const output = (await runGitBuffer(cwd, ['worktree', 'list', '--porcelain', '-z'])).toString('utf8')
    const records = parseGitWorktrees(output)
    const main = records[0]
    const registered = records.some((record) => resolve(record.path) === resolve(cwd))
    registry = output.endsWith('\0') && main && !registered ? null : { output }
    if (registered && main && resolve(main.path) !== resolve(cwd) && existsSync(main.path)) projectCwd = main.path
  } catch (error) {
    // Missing directories and unavailable Git must not erase project records.
    registry = { error }
  }
  observe?.(projectCwd, registry)
  return projectCwd
}

/** Rename the branch checked out by the requested worktree. */
export async function renameGitBranch(cwd: string, oldBranchName: string, newBranchName: string): Promise<BranchInfo> {
  const requestedCwd = resolve(cwd)
  const oldName = oldBranchName.trim()
  const newName = newBranchName.trim()
  if (!oldName) throw new Error('原分支名称不能为空')
  if (!newName) throw new Error('新分支名称不能为空')
  if (oldName === newName) throw new Error('新旧分支名称不能相同')

  await runGit(requestedCwd, ['branch', '-m', oldName, newName])
  const branches = await listBranchInfos(requestedCwd)
  return branches.find((branch) => branch.cwd === requestedCwd && branch.gitBranch === newName)
    ?? branches.find((branch) => branch.gitBranch === newName)
    ?? { name: newName, cwd: requestedCwd, gitBranch: newName, isMain: false }
}

const PROJECT_WORKTREE_DIRECTORY = '.pion-worktrees'

async function excludeWorktreeDirectory(root: string, hooks?: NativeWorktreeHooks): Promise<void> {
  const excludePath = resolve(root, (await runGit(root, ['rev-parse', '--path-format=absolute', '--git-path', 'info/exclude'], { trim: false })).replace(gitPathLineEnding, ''))
  const invalidFile = () => new Error('Git 本地排除文件不是稳定的普通文件')
  const sameSnapshot = (actual: BigIntStats, expected: BigIntStats): boolean =>
    actual.isFile() && actual.nlink === expected.nlink
    && actual.dev === expected.dev && actual.ino === expected.ino && actual.size === expected.size
    && actual.mtimeNs === expected.mtimeNs && actual.ctimeNs === expected.ctimeNs
  let existing: BigIntStats | undefined
  try {
    existing = await lstat(excludePath, { bigint: true })
    if (!existing.isFile()) throw invalidFile()
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
  }
  if (!existing) {
    await beforeWorktreeWrite(hooks)
    await mkdir(dirname(excludePath), { recursive: true })
  }
  // Windows has no supported O_NOFOLLOW. lstat/FD rechecks remain a normal
  // software path gate there (and on other platforms), not an OS sandbox.
  const flags = constants.O_RDWR | constants.O_APPEND | (process.platform === 'win32'
    ? 0 : (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0))
  if (!existing) await beforeWorktreeWrite(hooks)
  const file = await open(excludePath, flags | (existing ? 0 : constants.O_CREAT | constants.O_EXCL), 0o600)
  hooks?.opened(file)
  try {
    const snapshot = await file.stat({ bigint: true })
    if (!sameSnapshot(snapshot, existing ?? snapshot)) throw invalidFile()
    const checkSnapshot = async (): Promise<void> => {
      if (!sameSnapshot(await file.stat({ bigint: true }), snapshot)
        || !sameSnapshot(await lstat(excludePath, { bigint: true }), snapshot)) throw invalidFile()
    }
    if (!sameSnapshot(await lstat(excludePath, { bigint: true }), snapshot)) throw invalidFile()
    const buffer = Buffer.alloc(Number(snapshot.size) + 1)
    let length = 0
    while (length < buffer.length) {
      const { bytesRead } = await file.read(buffer, length, buffer.length - length, length)
      if (!bytesRead) break
      length += bytesRead
    }
    if (length !== Number(snapshot.size)) throw invalidFile()
    await checkSnapshot()
    const content = buffer.subarray(0, length).toString('utf8')
    const rule = `/${PROJECT_WORKTREE_DIRECTORY}/`
    if (content.split(/\r?\n/).includes(rule)) return
    if (snapshot.nlink !== 1n) throw invalidFile()
    const eol = content.includes('\r\n') ? '\r\n' : '\n'
    const addition = Buffer.from(`${content && !content.endsWith('\n') ? eol : ''}${rule}${eol}`, 'utf8')
    await beforeWorktreeWrite(hooks)
    await checkSnapshot()
    const { bytesWritten } = await file.write(addition, 0, addition.length, null)
    if (bytesWritten !== addition.length) throw invalidFile()
    const updated = await file.stat({ bigint: true })
    if (updated.nlink !== 1n || updated.dev !== snapshot.dev || updated.ino !== snapshot.ino
      || updated.size !== snapshot.size + BigInt(addition.length)
      || !sameSnapshot(await lstat(excludePath, { bigint: true }), updated)) throw invalidFile()
  } finally {
    try { await file.close(); hooks?.closed(file) } catch (error) {
      if (hooks) hooks.unknownClose(file, error)
      throw error
    }
  }
}

async function projectWorktreeContext(cwd: string) {
  const requestedRoot = resolve((await runGit(resolve(cwd), ['rev-parse', '--show-toplevel'], { trim: false })).replace(gitPathLineEnding, ''))
  const records = parseGitWorktrees(await runGit(requestedRoot, ['worktree', 'list', '--porcelain', '-z'], { trim: false }), true)
  if (!records[0] || !isAbsolute(records[0].path)
    || !records.some((record) => resolve(record.path) === requestedRoot)) throw new Error('无法确认主工作树目录')
  return { requestedRoot, records, root: await realpath(resolve(records[0].path)) }
}

async function worktreeDirectoryIdentity(path: string): Promise<string> {
  const stat = await lstat(path)
  if (stat.isSymbolicLink() || !stat.isDirectory() || await realpath(path) !== path) {
    throw new Error('工作树根目录不能是符号链接或非目录')
  }
  return `${stat.dev}:${stat.ino}`
}

async function prepareProjectWorktreeDirectory(root: string, hooks?: NativeWorktreeHooks): Promise<string> {
  // Ignore locally before creating anything in the working tree; never edit .gitignore.
  await excludeWorktreeDirectory(root, hooks)
  const worktreeRoot = join(root, PROJECT_WORKTREE_DIRECTORY)
  try {
    // Non-recursive mkdir cannot silently follow an existing directory symlink.
    await beforeWorktreeWrite(hooks)
    await mkdir(worktreeRoot)
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error
  }
  await worktreeDirectoryIdentity(worktreeRoot)
  try {
    await runGit(root, ['check-ignore', '--quiet', '--no-index', '--', `${PROJECT_WORKTREE_DIRECTORY}/`])
  } catch {
    throw new Error(`项目规则未忽略 ${PROJECT_WORKTREE_DIRECTORY}/，请先检查 Git 忽略配置`)
  }
  return worktreeRoot
}

/** A local ref can contain slashes; its checkout is always a single directory. */
export function worktreeDirectoryName(name: string): string {
  const folder = name.replace(/[/\\:]+/g, '-').replace(/^-+|-+$/g, '') || 'branch'
  return /^(?:\.{1,2}|\.git)$/i.test(folder) ? 'branch' : folder
}

/** Create a new branch and its worktree under <primary-project>/.pion-worktrees/. */
export async function createWorktreeBranch(cwd: string, branchName: string, hooks?: NativeWorktreeHooks): Promise<BranchInfo> {
  const name = branchName.trim()
  if (!name) throw new Error('分支名称不能为空')
  const { requestedRoot, records, root } = await projectWorktreeContext(cwd)
  await runGit(root, ['check-ref-format', '--branch', name])
  const worktreeRoot = await prepareProjectWorktreeDirectory(root, hooks)
  const rootIdentity = await worktreeDirectoryIdentity(worktreeRoot)
  const safeName = worktreeDirectoryName(name)
  const registeredPaths = new Set(records.map((record) => resolve(record.path)))
  let worktreeCwd = join(worktreeRoot, safeName)
  let suffix = 2
  for (;;) {
    if (!registeredPaths.has(worktreeCwd)) {
      try {
        // lstat also reserves dangling symlink entries, unlike existsSync.
        await lstat(worktreeCwd)
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') break
        throw error
      }
    }
    worktreeCwd = join(worktreeRoot, `${safeName}-${suffix}`)
    suffix += 1
  }

  if (await worktreeDirectoryIdentity(worktreeRoot) !== rootIdentity) throw new Error('工作树根目录已改变')
  // Keep the requested worktree's HEAD as the starting point; only its destination changes.
  await beforeWorktreeWrite(hooks)
  await runGit(requestedRoot, ['worktree', 'add', '-b', name, worktreeCwd, ...(hooks ? [hooks.expectedHead] : [])])
  const branch = (await listBranchInfos(root)).find((item) => item.cwd === resolve(worktreeCwd))
  return branch ?? { name, cwd: resolve(worktreeCwd), gitBranch: name, isMain: false }
}
