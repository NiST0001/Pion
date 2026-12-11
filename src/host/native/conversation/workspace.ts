import type { ProjectStore } from '../../../main/projects'
import { parseGitWorktrees, type ProjectWorktreeRegistry } from '../../../main/git'
import { runGitBuffer } from '../../../main/git/process'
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

/** Check the owner after both successful and failed actual completion. No race/timeout. */
async function owned<T>(assertCurrent: NativeWorkspaceAssertCurrent, read: () => Promise<T>): Promise<T> {
  assertCurrent()
  try { return await read() } finally { assertCurrent() }
}

type WorkspaceLookupMethod = Exclude<NativeWorkspaceMethod, 'project.catalog'>

/** Catalog uses the same registry semantics, with actual child/stdio close and
 * an explicit standalone outcome for registered directories outside a
 * worktree root, including ordinary projects inside a parent repository. */
export async function readCatalogWorktrees(
  cwd: string, assertCurrent: NativeWorkspaceAssertCurrent, registry?: ProjectWorktreeRegistry
) {
  assertCurrent()
  try {
    if (registry === null) return null
    if (registry && 'error' in registry) throw registry.error
    const output = registry ? registry.output : await owned(assertCurrent, async () => {
      const bytes = await runGitBuffer(cwd, ['worktree', 'list', '--porcelain', '-z'], { env: {
        LC_ALL: 'C', GIT_OPTIONAL_LOCKS: '0', GIT_NO_LAZY_FETCH: '1', GIT_TERMINAL_PROMPT: '0'
      } })
      return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes)
    })
    if (!output.endsWith('\0')) throw new Error('Invalid Git worktree registry')
    const records = parseGitWorktrees(output)
    if (!records[0]) throw new Error('Invalid Git worktree registry')
    // A registered subdirectory retains its own project/session bucket.
    if (!records.some(record => record.path === cwd)) return null
    const projectCwd = records[0].path
    return {
      selectionRevision: 1, cwd, projectCwd,
      worktrees: records.map(record => ({
        cwd: record.path, projectCwd, isMain: record.path === projectCwd,
        isCurrent: record.path === cwd,
        ...(record.branch ? { gitBranch: record.branch } : {})
      }))
    }
  } catch (error) {
    // canonicalProjectCwd's execFile error carries Git stderr separately.
    const detail = error instanceof Error
      ? ('stderr' in error && typeof error.stderr === 'string' ? error.stderr.trim() : error.message) : ''
    if (/^fatal: not a git repository \(or any (?:of the )?parent(?: directories)?\): \.git$/.test(detail)
      || (detail.startsWith('fatal: not a git repository (or any parent up to mount point ')
        && detail.endsWith(')\nStopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).'))) return null
    throw error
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
    async request<M extends WorkspaceLookupMethod>(
      method: M, rawParams: unknown, assertCurrent: NativeWorkspaceAssertCurrent
    ): Promise<NativeWorkspaceResponses[M]> {
      assertCurrent()
      const params = parseNativeWorkspaceParams(method, rawParams)
      let response: NativeWorkspaceResponses[WorkspaceLookupMethod]
      if (method === 'project.list') {
        const records = await owned(assertCurrent, () => projects.listGrouped())
        response = {
          selectionRevision: params.selectionRevision,
          // Whitelist wire fields rather than leaking historical unknown metadata.
          projects: records.map(({ cwd, name, addedAt, lastUsedAt }) => ({ cwd, name, addedAt, lastUsedAt }))
        }
      } else {
        const worktree = params as NativeWorkspaceParameters['project.worktrees']
        const registry = await readCatalogWorktrees(worktree.cwd, assertCurrent)
        if (!registry) throw new Error('Requested worktree is not registered')
        response = { ...registry, selectionRevision: worktree.selectionRevision }
      }
      assertCurrent()
      return response as NativeWorkspaceResponses[M]
    }
  }
}
