import { parseDesktopJson } from './handshake'
import type { ProjectMeta } from '../types'

/** Read-only directory queries. Revisions correlate UI selection, not authority. */
export const NATIVE_WORKSPACE_METHODS = ['project.list', 'project.worktrees'] as const
export type NativeWorkspaceMethod = typeof NATIVE_WORKSPACE_METHODS[number]
export interface NativeWorkspaceParameters {
  'project.list': { selectionRevision: number }
  'project.worktrees': { cwd: string; selectionRevision: number }
}
export interface NativeWorkspaceWorktree {
  cwd: string
  /** Primary Git worktree from the registered porcelain records. */
  projectCwd: string
  /** Exact requested worktree, independent of isMain. */
  isCurrent: boolean
  isMain: boolean
  /** Absent for detached HEAD; display labels convey no branch identity. */
  gitBranch?: string
}
export interface NativeWorkspaceResponses {
  'project.list': { selectionRevision: number; projects: ProjectMeta[] }
  'project.worktrees': {
    selectionRevision: number
    cwd: string
    projectCwd: string
    worktrees: NativeWorkspaceWorktree[]
  }
}

const fields = (value: unknown, keys: readonly string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key))
const cwd = (value: unknown): value is string =>
  typeof value === 'string' && value.length > 0 && value.length <= 4096 && !value.includes('\0')
  && (value.startsWith('/') || /^[A-Za-z]:[\\/]/.test(value) || value.startsWith('\\\\'))

/** Accept raw JSON only, retaining duplicate-key and numeric-token validation. */
export function parseNativeWorkspaceParams<M extends NativeWorkspaceMethod>(
  method: M, input: unknown
): NativeWorkspaceParameters[M] {
  const parsed = parseDesktopJson(input, 16 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  const worktrees = method === 'project.worktrees'
  if ((!worktrees && method !== 'project.list')
    || !fields(p, worktrees ? ['cwd', 'selectionRevision'] : ['selectionRevision'])
    || typeof p.selectionRevision !== 'number' || !Number.isSafeInteger(p.selectionRevision)
    || p.selectionRevision < 1 || (worktrees && !cwd(p.cwd))) {
    throw new Error('Invalid native workspace parameters')
  }
  return p as unknown as NativeWorkspaceParameters[M]
}
