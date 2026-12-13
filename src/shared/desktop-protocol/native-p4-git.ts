import type { GitCommitTreeCursor, GitCommitTreePage } from '../git-commit-tree'
import type { BranchInfo, GitDiffScope, GitFileStatus, GitOperation } from '../types'
import type { GitConflictStageModes } from '../operations'

export const NATIVE_GIT_CONFLICT_MUTATIONS = ['resolveConflict', 'continueOperation', 'abortOperation'] as const
export type NativeGitConflictMutation = typeof NATIVE_GIT_CONFLICT_MUTATIONS[number]
export const NATIVE_P4_GIT_OPERATIONS = ['status', 'diff', 'history', 'worktrees', 'changes', 'stage', 'unstage', 'commit', 'discard', 'createWorktree', 'deleteWorktree', 'renameBranch', 'applySelection', 'readConflict', ...NATIVE_GIT_CONFLICT_MUTATIONS] as const
export function isNativeGitConflictMutation(operation: string): operation is NativeGitConflictMutation {
  return (NATIVE_GIT_CONFLICT_MUTATIONS as readonly string[]).includes(operation)
}
export type NativeP4GitOperation = typeof NATIVE_P4_GIT_OPERATIONS[number]
/** Host-captured repository identity; revision includes refs/HEAD, index, dirty file
 * stamps and worktree registration. Never accept these fields from the UI. */
export interface NativeGitSource { root: string; stamp: string; revision: string }
export interface NativeGitSnapshot extends NativeGitSource { snapshotId: string }
export interface NativeGitStatus extends NativeGitSnapshot {
  branch: string | null; head: string | null; operation: GitOperation
  files: GitFileStatus[]; totalFiles: number; truncated: boolean
  mutationsEnabled: boolean
}
export interface NativeGitDiff extends NativeGitSnapshot {
  path: string; scope: GitDiffScope; binary: boolean
  lines: { id: string; hunkId: string; kind: 'context' | 'add' | 'delete' | 'meta'; text: string; oldLine?: number; newLine?: number }[]
  totalLines: number; truncated: boolean; selectable: boolean
  reviewReceipt: string | null; patchDigest: string; patchBytes: number
}
export interface NativeGitConflictArgs extends NativeGitSnapshot { path: string }
export interface NativeGitOperationArgs extends NativeGitSnapshot { confirmed: true; sideEffectsConfirmed: true }
export type NativeGitResolveConflictArgs = NativeGitConflictArgs & NativeGitOperationArgs & (
  { strategy: 'ours' | 'theirs'; content: null } | { strategy: 'content'; content: string; reviewReceipt: string }
)
export interface NativeGitConflict extends NativeGitSnapshot {
  path: string; binary: boolean; truncated: boolean
  stages: { base: boolean; ours: boolean; theirs: boolean }
  stageModes: GitConflictStageModes
  base: string | null; ours: string | null; theirs: string | null; working: string | null
  reviewReceipt: string | null
}
export type NativeGitConflictMutationResult = { refreshRequired: true } & (
  { outcome: 'completed'; changed: boolean } | { outcome: 'completed-review-unavailable' | 'temporary-cleanup-unconfirmed'; changed: null }
)
export interface NativeGitHistory extends NativeGitSnapshot { page: GitCommitTreePage }
export interface NativeGitWorktrees extends NativeGitSnapshot { worktrees: BranchInfo[]; truncated: boolean; worktreeMutationsEnabled: boolean }
export type NativeGitWorktreeOperation = 'createWorktree' | 'deleteWorktree' | 'renameBranch'
export interface NativeGitWorktreeArgs extends NativeGitSnapshot {
  confirmed: true; sideEffectsConfirmed: true; branch: string; cwd: string | null; newBranch?: string
}
/** Exact effects receipt; failure/unknown preserves published effects, never implies rollback. */
export interface NativeGitWorktreeResult {
  operation: NativeGitWorktreeOperation
  outcome: 'completed' | 'completed-review-unavailable' | 'partial' | 'unknown'
  cwd: string | null; branch: string; newBranch?: string
  worktree: 'created' | 'removed' | 'unchanged' | 'unknown'
  branchState: 'created' | 'removed' | 'renamed' | 'unchanged' | 'unknown'
  refreshRequired: true
}
export interface NativeGitMutationArgs extends NativeGitSnapshot {
  confirmed: true; sideEffectsConfirmed: true; paths: string[]; message: string | null
}
export interface NativeGitSelectionArgs extends NativeGitSnapshot {
  confirmed: true; sideEffectsConfirmed: true; path: string; action: 'stage' | 'unstage' | 'discard'
  reviewReceipt: string; patchDigest: string; patchBytes: number; hunkId: string | null; lineIds: string[]
}
export type NativeGitArgs = NativeGitSelectionArgs | NativeGitMutationArgs | NativeGitWorktreeArgs | {} | { snapshotId: string; stamp: string; revision: string; path: string; scope: GitDiffScope }
  | { view: 'review' | 'history' | 'worktrees' }
  | { cursor: GitCommitTreeCursor | null } | NativeGitConflictArgs | NativeGitResolveConflictArgs | NativeGitOperationArgs

function record(v: unknown): v is Record<string, unknown> { return !!v && typeof v === 'object' && !Array.isArray(v) }
function text(v: unknown): v is string { return typeof v === 'string' && v.length > 0 && !v.includes('\0') }
function branchName(v: unknown): v is string {
  return text(v) && v === v.trim() && !v.startsWith('-') && !/[\x00-\x20\x7f~^:?*\[\\]/.test(v)
    && !v.includes('..') && !v.includes('@{') && !v.endsWith('.')
    && v.split('/').every(p => p && !p.startsWith('.') && !p.endsWith('.lock'))
}
export function parseNativeP4GitArgs(operation: string, args: unknown): NativeGitArgs {
  if (!record(args)) throw new Error('Invalid Git arguments')
  if (operation === 'readConflict' || isNativeGitConflictMutation(operation)) {
    const allowed = ['root', 'stamp', 'revision', 'snapshotId']
    const write = operation !== 'readConflict'
    const file = operation === 'readConflict' || operation === 'resolveConflict'
    if (file) allowed.push('path')
    if (write) allowed.push('confirmed', 'sideEffectsConfirmed')
    if (operation === 'resolveConflict') {
      allowed.push('strategy', 'content')
      if (args.strategy === 'content') allowed.push('reviewReceipt')
    }
    if (!allowed.every(k => Object.hasOwn(args, k)) || !text(args.root)
      || !text(args.stamp) || !text(args.revision) || !text(args.snapshotId)
      || (write && (args.confirmed !== true || args.sideEffectsConfirmed !== true))
      || (file && (!text(args.path) || args.path[1] === ':'
        || args.path.includes('\\') || args.path.split('/').some(p => !p || p === '.' || p === '..')))) throw new Error('Invalid Git conflict intent')
    if (operation === 'resolveConflict' && (args.strategy === 'content'
      ? (typeof args.reviewReceipt !== 'string' || typeof args.content !== 'string')
      : ((args.strategy !== 'ours' && args.strategy !== 'theirs') || args.content !== null))) throw new Error('Invalid Git conflict strategy or content')
    return args as unknown as NativeGitConflictArgs | NativeGitResolveConflictArgs | NativeGitOperationArgs
  }
  if (operation === 'applySelection') {
    const allowed = ['root', 'stamp', 'revision', 'snapshotId', 'confirmed', 'sideEffectsConfirmed', 'path', 'action', 'reviewReceipt', 'patchDigest', 'patchBytes', 'hunkId', 'lineIds']
    if (!allowed.every(k => Object.hasOwn(args, k)) || !text(args.root)
      || !text(args.stamp) || !text(args.revision) || !text(args.snapshotId)
      || args.confirmed !== true || args.sideEffectsConfirmed !== true || !text(args.path)
      || args.path.startsWith('/') || args.path.includes('\\') || /^[a-z]:/i.test(args.path)
      || args.path.split('/').some(p => !p || p === '.' || p === '..')
      || !['stage', 'unstage', 'discard'].includes(args.action as string)
      || typeof args.reviewReceipt !== 'string' || !/^[a-f0-9]{64}$/.test(args.patchDigest as string)
      || !Number.isSafeInteger(args.patchBytes) || (args.patchBytes as number) <= 0
      || !Array.isArray(args.lineIds)
      || args.lineIds.some(id => !text(id)) || new Set(args.lineIds).size !== args.lineIds.length
      || (args.hunkId === null ? args.lineIds.length === 0 : !text(args.hunkId) || args.lineIds.length !== 0)) throw new Error('Invalid Git selection intent')
    return args as unknown as NativeGitSelectionArgs
  }
  if (operation === 'createWorktree' || operation === 'deleteWorktree' || operation === 'renameBranch') {
    const rename = operation === 'renameBranch'
    const allowed = ['snapshotId', 'stamp', 'revision', 'root', 'confirmed', 'sideEffectsConfirmed', 'branch', 'cwd', ...(rename ? ['newBranch'] : [])]
    if (!allowed.every(k => Object.hasOwn(args, k)) || !text(args.root)
      || !text(args.snapshotId) || !text(args.stamp) || !text(args.revision)
      || args.confirmed !== true || args.sideEffectsConfirmed !== true || !branchName(args.branch)
      || (operation === 'createWorktree' ? args.cwd !== null : !text(args.cwd))
      || (rename && (args.cwd !== args.root || !branchName(args.newBranch) || args.newBranch === args.branch))) throw new Error('Invalid worktree intent')
    return { root: args.root, snapshotId: args.snapshotId, stamp: args.stamp, revision: args.revision,
      confirmed: true, sideEffectsConfirmed: true, branch: args.branch, cwd: args.cwd as string | null,
      ...(rename ? { newBranch: args.newBranch as string } : {}) }
  }
  if (['stage', 'unstage', 'commit', 'discard'].includes(operation)) {
    const allowed = ['snapshotId', 'stamp', 'revision', 'root', 'confirmed', 'sideEffectsConfirmed', 'paths', 'message']
    if (!allowed.every(k => Object.hasOwn(args, k)) || !text(args.root)
      || !text(args.snapshotId) || !text(args.stamp) || !text(args.revision)
      || args.confirmed !== true || args.sideEffectsConfirmed !== true || !Array.isArray(args.paths)
      || (operation === 'discard' && args.paths.length !== 1) || new Set(args.paths).size !== args.paths.length
      || args.paths.some(p => !text(p) || p.startsWith('/') || p.includes('\\') || /^[a-z]:/i.test(p)
        || p.split('/').some(c => !c || c === '.' || c === '..'))
      || (operation === 'commit' ? (args.paths.length !== 0 || !text(args.message) || !args.message.trim())
        : (args.paths.length === 0 || args.message !== null))) throw new Error('Invalid confirmed Git mutation')
    return { root: args.root, snapshotId: args.snapshotId, stamp: args.stamp, revision: args.revision,
      confirmed: true, sideEffectsConfirmed: true, paths: args.paths as string[], message: args.message as string | null }
  }
  if (operation === 'changes' && (args.view === 'review' || args.view === 'history' || args.view === 'worktrees')) {
    return { view: args.view }
  }
  if (operation === 'status' || operation === 'worktrees') return {}
  if (operation === 'history' && Object.hasOwn(args, 'cursor')) {
    const c = args.cursor
    if (c === null) return { cursor: null }
    if (record(c) && typeof c.revision === 'string'
      && /^[0-9a-f]{64}$/.test(c.revision) && typeof c.offset === 'number' && Number.isSafeInteger(c.offset)
      && c.offset >= 0) {
      return { cursor: { revision: c.revision, offset: c.offset } }
    }
  }
  if (operation === 'diff'
    && text(args.stamp) && text(args.revision) && text(args.snapshotId) && text(args.path) && !args.path.startsWith('/') && !args.path.includes('\\')
    && !args.path.split('/').some(p => !p || p === '.' || p === '..') && !/^[a-z]:/i.test(args.path)
    && (args.scope === 'staged' || args.scope === 'unstaged')) {
    return { snapshotId: args.snapshotId, stamp: args.stamp, revision: args.revision, path: args.path, scope: args.scope }
  }
  throw new Error('Unsupported or invalid Git operation')
}
