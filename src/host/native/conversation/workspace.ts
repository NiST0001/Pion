import { isAbsolute, resolve } from 'node:path'
import type { ProjectStore } from '../../../main/projects'
import { parseGitWorktrees, runGit } from '../../../main/git'
import {
  parseNativeWorkspaceParams,
  type NativeWorkspaceMethod,
  type NativeWorkspaceParameters,
  type NativeWorkspaceResponses
} from '../../../shared/desktop-protocol/native-workspace'

export type NativeWorkspaceAssertCurrent = () => void
/** Inject the existing store; this adapter owns no store, Agent or lifecycle. */
export interface NativeWorkspaceDependencies {
  projects: Pick<ProjectStore, 'listGrouped'>
}

function exactCwd(cwd: string): void {
  if (!isAbsolute(cwd) || resolve(cwd) !== cwd || cwd.includes('\0')) {
    throw new Error('Explicit canonical worktree cwd required')
  }
}

/** Check the owner after both successful and failed actual completion. No race/timeout. */
async function owned<T>(assertCurrent: NativeWorkspaceAssertCurrent, read: () => Promise<T>): Promise<T> {
  assertCurrent()
  try { return await read() } finally { assertCurrent() }
}

/**
 * GitService currently has no directory API. Reuse main/git's actual NUL registry
 * parser/runner, avoiding listBranchInfos' error-to-main fallback and any file scan.
 * Detached HEAD remains detached. No fetch, status, checkout or config writes.
 */
async function readWorktrees(
  params: NativeWorkspaceParameters['project.worktrees'], assertCurrent: NativeWorkspaceAssertCurrent
): Promise<NativeWorkspaceResponses['project.worktrees']> {
  exactCwd(params.cwd)
  const rootOutput = await owned(assertCurrent, () => runGit(params.cwd,
    ['rev-parse', '--show-toplevel'], { trim: false }))
  const root = rootOutput.replace(process.platform === 'win32' ? /\r?\n$/ : /\n$/, '')
  exactCwd(root)
  if (root !== params.cwd) throw new Error('Requested cwd is not an exact Git worktree root')
  const output = await owned(assertCurrent, () => runGit(root,
    ['worktree', 'list', '--porcelain', '-z'], { trim: false }))
  // Successful empty/malformed output is an error too; preserve the caller's old UI.
  if (!output.endsWith('\0')) throw new Error('Invalid Git worktree registry')
  const records = parseGitWorktrees(output)
  const seen = new Set<string>()
  for (const record of records) {
    exactCwd(record.path)
    if (seen.has(record.path)) throw new Error('Ambiguous Git worktree registry')
    seen.add(record.path)
  }
  if (!records[0] || !seen.has(root)) throw new Error('Requested worktree is not registered')
  const projectCwd = records[0].path
  assertCurrent()
  return {
    selectionRevision: params.selectionRevision, cwd: params.cwd, projectCwd,
    worktrees: records.map(record => ({
      cwd: record.path, projectCwd, isMain: record.path === projectCwd,
      isCurrent: record.path === params.cwd,
      ...(record.branch ? { gitBranch: record.branch } : {})
    }))
  }
}

/**
 * Parent agent-service calls request(method, JSON.stringify(params), assertCurrent)
 * inside its existing owner.run / profile writer fence. Keep the actual Promise
 * admitted through shutdown; retirement only rejects publication, never ends Git.
 * Rejections propagate unchanged (no empty-list fallback or retained UI mutation).
 */
export function createNativeWorkspaceService({ projects }: NativeWorkspaceDependencies) {
  return {
    async request<M extends NativeWorkspaceMethod>(
      method: M, rawParams: unknown, assertCurrent: NativeWorkspaceAssertCurrent
    ): Promise<NativeWorkspaceResponses[M]> {
      assertCurrent()
      const params = parseNativeWorkspaceParams(method, rawParams)
      let response: NativeWorkspaceResponses[NativeWorkspaceMethod]
      if (method === 'project.list') {
        const records = await owned(assertCurrent, () => projects.listGrouped())
        response = {
          selectionRevision: params.selectionRevision,
          // Whitelist wire fields rather than leaking historical unknown metadata.
          projects: records.map(({ cwd, name, addedAt, lastUsedAt }) => ({ cwd, name, addedAt, lastUsedAt }))
        }
      } else {
        response = await readWorktrees(params as NativeWorkspaceParameters['project.worktrees'], assertCurrent)
      }
      assertCurrent()
      return response as NativeWorkspaceResponses[M]
    }
  }
}
