import { isAbsolute, resolve, sep } from 'node:path'
import { runGit, type NativeWorktreeHooks } from '../git'

interface WorktreeRecord {
  path: string
  head: string
  branch?: string
  detached: boolean
  locked: boolean
  prunable: boolean
}

const SHA = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/
const LEGACY_ROLE_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
const LEGACY_CANDIDATE_BRANCH = /^pion\/[0-9a-f]{8}\/candidate$/i
function fail(message: string): never { throw new Error(message) }

function isHistoricalRoleWorktree(target: string, branch: string): boolean {
  // Retain the deletion gate without loading retired workflow state. Recognize
  // both layouts and the candidate ref even if its worktree was moved.
  const parts = target.split(sep).map((part) => part.toLowerCase())
  return LEGACY_CANDIDATE_BRANCH.test(branch) || parts.some((part, index) =>
    part === '.pion-workflow-worktrees' || (part === 'workflow-worktrees'
      && (index === parts.length - 1 || LEGACY_ROLE_ID.test(parts[index + 1]))))
}

/** -z fields are terminated by NUL, and records by an additional NUL. Never split paths on LF. */
export function parseDeletionWorktrees(output: string): WorktreeRecord[] {
  if (!output || output.length > 4 * 1024 * 1024 || !output.endsWith('\0\0')) fail('工作树登记格式无效')
  const records: WorktreeRecord[] = []
  let fields: string[] = []
  for (const field of output.split('\0').slice(0, -1)) {
    if (field) { fields.push(field); continue }
    if (!fields.length || !fields[0].startsWith('worktree ')) fail('工作树登记格式无效')
    const record: WorktreeRecord = { path: fields[0].slice(9), head: '', detached: false, locked: false, prunable: false }
    const seen = new Set<string>()
    for (const item of fields.slice(1)) {
      const key = item.split(' ', 1)[0]
      if (seen.has(key)) fail('工作树登记字段重复')
      seen.add(key)
      if (item.startsWith('HEAD ')) record.head = item.slice(5)
      else if (item.startsWith('branch refs/heads/')) record.branch = item.slice(18)
      else if (item === 'detached') record.detached = true
      else if (item === 'locked' || item.startsWith('locked ')) record.locked = true
      else if (item === 'prunable' || item.startsWith('prunable ')) record.prunable = true
      else fail('不支持的工作树登记字段')
    }
    if (!isAbsolute(record.path) || !SHA.test(record.head)) fail('工作树登记路径或提交无效')
    records.push(record)
    fields = []
  }
  if (fields.length || new Set(records.map((r) => resolve(r.path))).size !== records.length) fail('工作树登记格式无效')
  return records
}

function pathInput(value: unknown): string {
  if (typeof value !== 'string' || !value || value.length > 4096 || value.includes('\0') || !isAbsolute(value)
    || resolve(value) !== value || value.split(/[\\/]/).some((part) => part.toLowerCase() === '.git')) fail('工作树路径无效')
  return value
}
function branchInput(value: unknown): string {
  if (typeof value !== 'string' || !value || value.length > 512 || value.startsWith('-')
    || /[\x00-\x20\x7f]/.test(value) || value.startsWith('refs/')) fail('分支名称无效')
  return value
}
const git = (cwd: string, args: string[]) => runGit(cwd, args, { trim: false, timeout: 30_000 })

/** Non-force Git operations only; the caller owns the actual mutation lane. */
export async function prepareWorktreeBranchDeletion(
  projectCwd: string, targetCwd: string, branchName: string,
  assertIdle: () => void | Promise<void>, nativeHooks?: NativeWorktreeHooks
): Promise<() => Promise<{ worktreeRemoved: boolean; branchDeleted: boolean; warning?: string }>> {
  const root = pathInput(projectCwd)
  const target = pathInput(targetCwd)
  const name = branchInput(branchName)
  if (isHistoricalRoleWorktree(target, name)) fail('历史工作流工作树或候选分支已保留')
  if (typeof assertIdle !== 'function') fail('缺少工作树空闲检查')
  await assertIdle()
  let attempted = false
  return async () => {
    if (attempted) fail('删除事务已经尝试，不自动重试')
    attempted = true
    await assertIdle()
    if (nativeHooks) {
      await nativeHooks.beforeFirstWrite()
      await nativeHooks.beforeEachWrite()
    }
    await git(root, ['worktree', 'remove', '--', target])

    try {
      await assertIdle()
      await nativeHooks?.beforeEachWrite()
      await git(root, ['branch', '-d', '--', name])
      return { worktreeRemoved: true, branchDeleted: true }
    } catch {
      return { worktreeRemoved: true, branchDeleted: false, warning: '工作树已移除；Git 分支删除失败，分支保留，请刷新后检查。' }
    }
  }
}

export async function deleteWorktreeBranch(
  projectCwd: string, targetCwd: string, branchName: string,
  assertIdle: () => void | Promise<void>
): Promise<{ worktreeRemoved: boolean; branchDeleted: boolean; warning?: string }> {
  const commit = await prepareWorktreeBranchDeletion(projectCwd, targetCwd, branchName, assertIdle)
  return commit()
}
