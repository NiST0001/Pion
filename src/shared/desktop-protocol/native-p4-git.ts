import { GIT_COMMIT_TREE_PAGE_SIZE, type GitCommitTreeCursor, type GitCommitTreePage } from '../git-commit-tree'
import type { BranchInfo, GitDiffScope, GitFileStatus, GitOperation } from '../types'

export const NATIVE_P4_GIT_OPERATIONS = ['status', 'diff', 'history', 'worktrees', 'stage', 'unstage', 'commit', 'discard', 'createWorktree', 'deleteWorktree', 'renameBranch', 'applySelection'] as const
export type NativeP4GitOperation = typeof NATIVE_P4_GIT_OPERATIONS[number]
export const NATIVE_GIT_FILE_LIMIT = 512
export const NATIVE_GIT_DIFF_LINES = 120
export const NATIVE_GIT_DIFF_BYTES = 64 * 1024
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
  | { cursor: GitCommitTreeCursor | null }

function record(v: unknown): v is Record<string, unknown> { return !!v && typeof v === 'object' && !Array.isArray(v) }
function text(v: unknown, max = 4096): v is string { return typeof v === 'string' && v.length > 0 && v.length <= max && !v.includes('\0') }
function branchName(v: unknown): v is string {
  return text(v, 512) && v === v.trim() && !v.startsWith('-') && !/[\x00-\x20\x7f~^:?*\[\\]/.test(v)
    && !v.includes('..') && !v.includes('@{') && !v.endsWith('.')
    && v.split('/').every(p => p && !p.startsWith('.') && !p.endsWith('.lock'))
}
export function parseNativeP4GitArgs(operation: string, args: unknown): NativeGitArgs {
  if (!record(args)) throw new Error('Invalid Git arguments')
  const keys = Object.keys(args)
  if (operation === 'applySelection') {
    const allowed = ['root', 'stamp', 'revision', 'snapshotId', 'confirmed', 'sideEffectsConfirmed', 'path', 'action', 'reviewReceipt', 'patchDigest', 'patchBytes', 'hunkId', 'lineIds']
    if (keys.length !== allowed.length || !keys.every(k => allowed.includes(k)) || !text(args.root)
      || !text(args.stamp, 512) || !text(args.revision, 512) || !text(args.snapshotId, 256)
      || args.confirmed !== true || args.sideEffectsConfirmed !== true || !text(args.path)
      || args.path.startsWith('/') || args.path.includes('\\') || /^[a-z]:/i.test(args.path)
      || args.path.split('/').some(p => !p || p === '.' || p === '..')
      || !['stage', 'unstage', 'discard'].includes(args.action as string)
      || !text(args.reviewReceipt, 128) || !/^[a-f0-9]{64}$/.test(args.patchDigest as string)
      || !Number.isSafeInteger(args.patchBytes) || (args.patchBytes as number) <= 0 || (args.patchBytes as number) > NATIVE_GIT_DIFF_BYTES
      || !Array.isArray(args.lineIds) || args.lineIds.length > NATIVE_GIT_DIFF_LINES
      || args.lineIds.some(id => !text(id, 512)) || new Set(args.lineIds).size !== args.lineIds.length
      || (args.hunkId === null ? args.lineIds.length === 0 : !text(args.hunkId, 512) || args.lineIds.length !== 0)) throw new Error('Invalid Git selection intent')
    return args as unknown as NativeGitSelectionArgs
  }
  if (operation === 'createWorktree' || operation === 'deleteWorktree' || operation === 'renameBranch') {
    const rename = operation === 'renameBranch'
    const allowed = ['snapshotId', 'stamp', 'revision', 'root', 'confirmed', 'sideEffectsConfirmed', 'branch', 'cwd', ...(rename ? ['newBranch'] : [])]
    if (keys.length !== allowed.length || !keys.every(k => allowed.includes(k)) || !text(args.root)
      || !text(args.snapshotId, 256) || !text(args.stamp, 512) || !text(args.revision, 512)
      || args.confirmed !== true || args.sideEffectsConfirmed !== true || !branchName(args.branch)
      || (operation === 'createWorktree' ? args.cwd !== null : !text(args.cwd))
      || (rename && (args.cwd !== args.root || !branchName(args.newBranch) || args.newBranch === args.branch))) throw new Error('Invalid worktree intent')
    return { root: args.root, snapshotId: args.snapshotId, stamp: args.stamp, revision: args.revision,
      confirmed: true, sideEffectsConfirmed: true, branch: args.branch, cwd: args.cwd as string | null,
      ...(rename ? { newBranch: args.newBranch as string } : {}) }
  }
  if (['stage', 'unstage', 'commit', 'discard'].includes(operation)) {
    const allowed = ['snapshotId', 'stamp', 'revision', 'root', 'confirmed', 'sideEffectsConfirmed', 'paths', 'message']
    if (keys.length !== allowed.length || !keys.every(k => allowed.includes(k)) || !text(args.root)
      || !text(args.snapshotId, 256) || !text(args.stamp, 512) || !text(args.revision, 512)
      || args.confirmed !== true || args.sideEffectsConfirmed !== true || !Array.isArray(args.paths)
      || args.paths.length > 200 || (operation === 'discard' && args.paths.length !== 1) || new Set(args.paths).size !== args.paths.length
      || args.paths.some(p => !text(p) || p.startsWith('/') || p.includes('\\') || /^[a-z]:/i.test(p)
        || p.split('/').some(c => !c || c === '.' || c === '..'))
      || (operation === 'commit' ? (args.paths.length !== 0 || !text(args.message, 10000) || !args.message.trim())
        : (args.paths.length === 0 || args.message !== null))) throw new Error('Invalid confirmed Git mutation')
    return { root: args.root, snapshotId: args.snapshotId, stamp: args.stamp, revision: args.revision,
      confirmed: true, sideEffectsConfirmed: true, paths: args.paths as string[], message: args.message as string | null }
  }
  if ((operation === 'status' || operation === 'worktrees') && keys.length === 0) return {}
  if (operation === 'history' && keys.length === 1 && keys[0] === 'cursor') {
    const c = args.cursor
    if (c === null) return { cursor: null }
    if (record(c) && Object.keys(c).length === 2 && typeof c.revision === 'string'
      && /^[0-9a-f]{64}$/.test(c.revision) && typeof c.offset === 'number' && Number.isSafeInteger(c.offset)
      && c.offset >= 0 && c.offset <= 0x7fff_ffff - GIT_COMMIT_TREE_PAGE_SIZE) {
      return { cursor: { revision: c.revision, offset: c.offset } }
    }
  }
  if (operation === 'diff' && keys.length === 5 && keys.every(k => ['snapshotId', 'stamp', 'revision', 'path', 'scope'].includes(k))
    && text(args.stamp, 512) && text(args.revision, 512) && text(args.snapshotId, 256) && text(args.path) && !args.path.startsWith('/') && !args.path.includes('\\')
    && !args.path.split('/').some(p => !p || p === '.' || p === '..') && !/^[a-z]:/i.test(args.path)
    && (args.scope === 'staged' || args.scope === 'unstaged')) {
    return { snapshotId: args.snapshotId, stamp: args.stamp, revision: args.revision, path: args.path, scope: args.scope }
  }
  throw new Error('Unsupported or invalid Git operation')
}
