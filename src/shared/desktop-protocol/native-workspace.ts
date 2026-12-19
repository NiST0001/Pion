import type { ProjectMeta } from '../types'

/** Read-only directory queries. Revisions and generations correlate views, not authority. */
export const NATIVE_WORKSPACE_METHODS = ['project.list', 'project.worktrees', 'project.catalog'] as const
export type NativeWorkspaceMethod = typeof NATIVE_WORKSPACE_METHODS[number]
export interface NativeWorkspaceParameters {
  'project.list': { selectionRevision: number }
  'project.worktrees': { cwd: string; selectionRevision: number }
  'project.catalog': { generation: number; offset: number }
}
export const NATIVE_PROJECT_CATALOG_LABEL_POINTS = 120

export type NativeProjectCatalogItem =
  | { kind: 'project'; cwd: string; name: string }
  | { kind: 'worktree'; projectCwd: string; cwd: string; name: string; gitBranch?: string }
  | { kind: 'session'; cwd: string; path: string; id: string; label: string; mtime?: number; totalTokens?: number }
  | { kind: 'unavailable'; cwd: string }
  | { kind: 'topologyUnavailable'; cwd: string }
export interface NativeProjectCatalogPage {
  generation: number
  offset: number
  /** Only the next issued offset is usable. Empty items means an empty catalog at offset 0. */
  nextOffset: number | null
  items: NativeProjectCatalogItem[]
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
  'project.catalog': NativeProjectCatalogPage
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
  && keys.every(key => Object.hasOwn(value, key))
export const isNativeAbsolutePath = (value: unknown): value is string =>
  typeof value === 'string' && value.length > 0 && !value.includes('\0')
  && (value.startsWith('/') || /^[A-Za-z]:[\\/]/.test(value) || value.startsWith('\\\\'))

/** Read-only workspace parameters use ordinary JSON values and typed domains. */
export function parseNativeWorkspaceParams<M extends NativeWorkspaceMethod>(
  method: M, input: unknown
): NativeWorkspaceParameters[M] {
  if (typeof input !== 'string') throw new Error('Invalid native workspace parameters')
  return validateNativeWorkspaceParams(method, JSON.parse(input))
}

export function validateNativeWorkspaceParams<M extends NativeWorkspaceMethod>(
  method: M, p: unknown
): NativeWorkspaceParameters[M] {
  if (method === 'project.catalog') {
    if (!fields(p, ['generation', 'offset']) || typeof p.generation !== 'number'
      || !Number.isSafeInteger(p.generation) || p.generation < 1 || typeof p.offset !== 'number'
      || !Number.isSafeInteger(p.offset) || p.offset < 0) throw new Error('Invalid project catalog parameters')
    return { generation: p.generation, offset: p.offset } as NativeWorkspaceParameters[M]
  }
  const worktrees = method === 'project.worktrees'
  if ((!worktrees && method !== 'project.list')
    || !fields(p, worktrees ? ['cwd', 'selectionRevision'] : ['selectionRevision'])
    || typeof p.selectionRevision !== 'number' || !Number.isSafeInteger(p.selectionRevision)
    || p.selectionRevision < 1 || (worktrees && !isNativeAbsolutePath(p.cwd))) {
    throw new Error('Invalid native workspace parameters')
  }
  return { selectionRevision: p.selectionRevision, ...(worktrees && { cwd: p.cwd }) } as NativeWorkspaceParameters[M]
}
