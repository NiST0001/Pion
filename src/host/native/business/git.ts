import { createHash, randomUUID } from 'node:crypto'
import { isAbsolute, resolve } from 'node:path'
import { Buffer } from 'node:buffer'
import type { GitService } from '../../../main/git-service'
import type { BranchInfo, GitWorkspaceSnapshot } from '../../../shared/types'
import type { GitCommitTreeCursor } from '../../../shared/git-commit-tree'
import { NATIVE_P4_GIT_OPERATIONS, NATIVE_GIT_FILE_LIMIT, NATIVE_GIT_DIFF_LINES, NATIVE_GIT_DIFF_BYTES,
  parseNativeP4GitArgs, type NativeGitSource, type NativeGitDiff, type NativeGitSelectionArgs, type NativeGitMutationArgs, type NativeGitWorktreeArgs, type NativeGitWorktreeOperation } from '../../../shared/desktop-protocol/native-p4-git'
import type { NativeBusinessContext, NativeBusinessDomain } from './types'

export interface NativeP4GitPorts {
  /** Composition must positively verify no-lazy-fetch and no optional index writes
   * for status/diff as well as history. Missing proof keeps the entire domain closed. */
  assertOfflineReads?(): void
  git: Pick<GitService, 'getStatus' | 'getDiff' | 'getCommitTree'>
  /** Strict local metadata receipt, including root directory identity and Git
   * registration/refs/index/dirty source revision. Errors propagate, never synthesize
   * an empty repo or listBranchInfos' non-Git fallback. No SDK/open/fetch/auth. */
  captureSource(cwd: string): Promise<NativeGitSource>
  /** Use original read service with strict successful registration provenance. */
  listWorktrees(cwd: string): Promise<BranchInfo[]>
  mutationsAvailable?(cwd: string): boolean
  mutate?(operation: 'stage' | 'unstage' | 'commit' | 'discard', args: NativeGitMutationArgs, assertCaptured: () => void): Promise<unknown>
  applySelection?(args: NativeGitSelectionArgs, assertCaptured: () => void): Promise<unknown>
  worktreesAvailable?(cwd: string): boolean
  mutateWorktree?(operation: NativeGitWorktreeOperation, args: NativeGitWorktreeArgs, ownerId: number, assertCaptured: () => void): Promise<unknown>
}
const sameSource = (a: NativeGitSource, b: NativeGitSource): boolean =>
  a.root === b.root && a.stamp === b.stamp && a.revision === b.revision
function assertSource(s: NativeGitSource, cwd: string): void {
  if (s.root !== cwd || !s.stamp || !s.revision || s.stamp.length > 512 || s.revision.length > 512) throw new Error('Unverified Git repository source')
}
function sameSnapshot(a: GitWorkspaceSnapshot, b: GitWorkspaceSnapshot): boolean {
  return a.root === b.root && a.snapshotId === b.snapshotId && a.head === b.head && a.branch === b.branch && a.operation === b.operation
}
/** Review and confirmed writes. A timeout/retirement never frees an in-flight service call.
 * Composition retains service shutdown ownership; this domain only drains its calls. */
export function createNativeP4GitDomain(ports: NativeP4GitPorts): NativeBusinessDomain {
  let retired = false
  let pending: Promise<unknown> | undefined
  // Only a successfully published review can authorize writes. Consume before
  // invoking; command failure/unknown/late completion never revives its receipt.
  let review: { source: NativeGitSource; snapshotId: string; ownerId: number; target: string; complete: boolean; registeredBranch?: string } | undefined
  let selectionReview: { args: NativeGitSelectionArgs; ownerId: number; target: string; hunks: Map<string, Set<string>> } | undefined
  const assertLive = (ctx: NativeBusinessContext): void => {
    ctx.assertCurrent()
    if (retired) throw new Error('Git domain retired')
  }
  async function run(operation: string, raw: unknown, ctx: NativeBusinessContext): Promise<unknown> {
    const args = parseNativeP4GitArgs(operation, raw)
    assertLive(ctx)
    if (!ports.assertOfflineReads) throw new Error('Offline Git read capability unavailable')
    ports.assertOfflineReads()
    const cwd = ctx.target?.cwd
    if (!cwd || !isAbsolute(cwd) || resolve(cwd) !== cwd) throw new Error('Exact selected Git cwd required')
    const source = await ports.captureSource(cwd); assertLive(ctx); assertSource(source, cwd)
    const before = await ports.git.getStatus(cwd); assertLive(ctx)
    if (before.root !== cwd) throw new Error('Git root differs from selected cwd')
    let result: unknown
    let currentRegisteredBranch: string | undefined
    if (operation === 'applySelection' && 'reviewReceipt' in args) {
      const captured = selectionReview; selectionReview = undefined; review = undefined
      if (!captured || captured.ownerId !== ctx.ownerId || captured.target !== JSON.stringify(ctx.target)
        || !sameSource(args, source) || !sameSource(captured.args, source) || before.snapshotId !== args.snapshotId
        || captured.args.snapshotId !== args.snapshotId || captured.args.path !== args.path
        || captured.args.reviewReceipt !== args.reviewReceipt || captured.args.patchDigest !== args.patchDigest
        || captured.args.patchBytes !== args.patchBytes
        || (args.action === 'unstage') !== (captured.args.action === 'unstage')
        || before.operation !== 'none' || before.conflictCount
        || (args.hunkId !== null ? !captured.hunks.has(args.hunkId) : args.lineIds.some(id => ![...captured.hunks.values()].some(ids => ids.has(id))))) throw new Error('Git selection review stale; refresh diff')
      if (!ports.applySelection || !ports.mutationsAvailable?.(cwd)) throw new Error('Git selection unavailable')
      return ports.applySelection(args, () => assertLive(ctx))
    }
    if ((operation === 'createWorktree' || operation === 'deleteWorktree' || operation === 'renameBranch') && 'branch' in args) {
      const captured = review; review = undefined; selectionReview = undefined
      if (!captured || !captured.complete || captured.ownerId !== ctx.ownerId || captured.target !== JSON.stringify(ctx.target)
        || args.root !== cwd || args.snapshotId !== captured.snapshotId || before.snapshotId !== args.snapshotId
        || !sameSource(captured.source, source) || !sameSource(args, source)) throw new Error('Worktree review stale; refresh status')
      if (operation === 'renameBranch' && (args.cwd !== cwd || captured.registeredBranch !== args.branch
        || before.branch !== args.branch || !before.head
        || before.operation !== 'none' || before.conflictCount !== 0 || before.files.length !== 0)) throw new Error('Rename requires the clean, checked-out branch of the selected registered worktree')
      if (!ports.mutateWorktree || !ports.worktreesAvailable?.(cwd)) throw new Error('Worktree lifecycle unavailable')
      return ports.mutateWorktree(operation, args, ctx.ownerId, () => assertLive(ctx))
    }
    if (['stage', 'unstage', 'commit', 'discard'].includes(operation) && 'paths' in args) {
      const captured = review
      review = undefined; selectionReview = undefined
      if (!captured || !captured.complete || captured.ownerId !== ctx.ownerId || captured.target !== JSON.stringify(ctx.target) || args.root !== cwd || args.snapshotId !== captured.snapshotId
        || before.snapshotId !== args.snapshotId || !sameSource(captured.source, source) || !sameSource(args, source)) throw new Error('Git mutation review stale; refresh review')
      if (!ports.mutate || !ports.mutationsAvailable?.(cwd)) throw new Error('Git mutation gates unavailable')
      if (before.operation !== 'none' || before.conflictCount) throw new Error('Git operation/conflicts require dedicated resolution')
      if (args.paths.some(path => !before.files.some(file => file.path === path && !file.conflicted
        && (operation === 'stage' || operation === 'discard' ? file.unstaged : file.staged)))) throw new Error('Git mutation paths stale')
      if (operation === 'commit' && !before.stagedCount) throw new Error('Git staged changes required')
      return ports.mutate(operation as 'stage' | 'unstage' | 'commit' | 'discard', args, () => assertLive(ctx))
    }
    if (operation === 'status') {
      // Budget metadata as well as row count; no unbounded path projection.
      let bytes = 0
      const files = [] as typeof before.files
      for (const file of before.files) {
        bytes += Buffer.byteLength(JSON.stringify(file), 'utf8')
        if (files.length >= NATIVE_GIT_FILE_LIMIT || bytes > NATIVE_GIT_DIFF_BYTES) break
        files.push({ ...file })
      }
      result = { ...source, snapshotId: before.snapshotId, branch: before.branch, head: before.head,
        operation: before.operation, files, totalFiles: before.files.length,
        truncated: files.length !== before.files.length,
        mutationsEnabled: files.length === before.files.length && before.operation === 'none' && !before.conflictCount && Boolean(ports.mutationsAvailable?.(cwd)) }
    } else if (operation === 'diff' && 'scope' in args) {
      selectionReview = undefined
      if (args.snapshotId !== before.snapshotId || args.stamp !== source.stamp || args.revision !== source.revision || !before.files.some(f => f.path === args.path)) throw new Error('Git snapshot stale; refresh review')
      const diff = await ports.git.getDiff(cwd, args.path, args.scope); assertLive(ctx)
      if (diff.snapshotId !== before.snapshotId || diff.path !== args.path || diff.scope !== args.scope) throw new Error('Git diff source changed')
      const lines: NativeGitDiff['lines'] = []
      let bytes = 0, totalLines = 0, clipped = false
      for (const hunk of diff.hunks) {
        for (const line of [{ kind: 'meta' as const, text: hunk.header }, ...hunk.lines]) {
          totalLines++
          const size = Buffer.byteLength(line.text, 'utf8')
          if (clipped || lines.length >= NATIVE_GIT_DIFF_LINES || bytes + size > NATIVE_GIT_DIFF_BYTES) { clipped = true; continue }
          bytes += size
          lines.push({ id: 'id' in line ? line.id : hunk.id, hunkId: hunk.id, kind: line.kind, text: line.text,
            ...('oldLine' in line && line.oldLine !== undefined ? { oldLine: line.oldLine } : {}),
            ...('newLine' in line && line.newLine !== undefined ? { newLine: line.newLine } : {}) })
        }
      }
      const patchBytes = Buffer.byteLength(diff.rawPatch, 'utf8')
      const patchDigest = createHash('sha256').update(diff.rawPatch).digest('hex')
      const file = before.files.find(f => f.path === args.path)!
      const selectable = !clipped && patchBytes > 0 && patchBytes <= NATIVE_GIT_DIFF_BYTES && diff.selectable && !diff.binary
        && !diff.oldPath && !['renamed', 'copied', 'untracked'].includes(file.kind) && !file.conflicted
        && before.operation === 'none' && !before.conflictCount && Boolean(ports.applySelection && ports.mutationsAvailable?.(cwd))
      result = { ...source, snapshotId: before.snapshotId, path: args.path, scope: args.scope,
        binary: diff.binary, lines, totalLines, truncated: clipped, selectable, patchDigest, patchBytes,
        reviewReceipt: selectable ? randomUUID() : null }
    } else if (operation === 'history' && 'cursor' in args) {
      const page = await ports.git.getCommitTree(cwd, (args.cursor ?? undefined) as GitCommitTreeCursor | undefined); assertLive(ctx)
      if (page.root !== cwd || page.head !== before.head || page.currentBranch !== before.branch
        || (args.cursor && page.revision !== args.cursor.revision)) throw new Error('Git history source changed')
      if (Buffer.byteLength(JSON.stringify(page), 'utf8') > 192 * 1024) throw new Error('Git history metadata exceeds display budget')
      result = { ...source, snapshotId: before.snapshotId, page }
    } else if (operation === 'worktrees') {
      const worktrees = await ports.listWorktrees(cwd); assertLive(ctx)
      if (!worktrees.some(w => w.cwd === cwd) || worktrees.some(w => !isAbsolute(w.cwd) || resolve(w.cwd) !== w.cwd)
        || new Set(worktrees.map(w => w.cwd)).size !== worktrees.length) throw new Error('Unverified worktree registration')
      if (worktrees.length > NATIVE_GIT_FILE_LIMIT || Buffer.byteLength(JSON.stringify(worktrees), 'utf8') > NATIVE_GIT_DIFF_BYTES) throw new Error('Worktree metadata exceeds display budget')
      currentRegisteredBranch = worktrees.find(w => w.cwd === cwd)?.gitBranch
      if (review) review.registeredBranch = undefined
      result = { ...source, snapshotId: before.snapshotId, worktrees, truncated: false, worktreeMutationsEnabled: Boolean(ports.worktreesAvailable?.(cwd)) }
    } else throw new Error('Unsupported Git operation')
    const after = await ports.git.getStatus(cwd); assertLive(ctx)
    const afterSource = await ports.captureSource(cwd); assertLive(ctx); assertSource(afterSource, cwd)
    if (!sameSnapshot(before, after) || !sameSource(source, afterSource)) throw new Error('Git source changed; refresh review')
    if (operation === 'diff' && 'scope' in args) {
      const diff = result as NativeGitDiff
      if (diff.selectable && diff.reviewReceipt) {
        const hunks = new Map<string, Set<string>>()
        for (const line of diff.lines) {
          if (!hunks.has(line.hunkId)) hunks.set(line.hunkId, new Set())
          if (line.kind === 'add' || line.kind === 'delete') hunks.get(line.hunkId)!.add(line.id)
        }
        selectionReview = { ownerId: ctx.ownerId, target: JSON.stringify(ctx.target), hunks,
          args: { ...source, snapshotId: diff.snapshotId, path: diff.path, action: diff.scope === 'staged' ? 'unstage' : 'stage',
            confirmed: true, sideEffectsConfirmed: true, reviewReceipt: diff.reviewReceipt, patchDigest: diff.patchDigest,
            patchBytes: diff.patchBytes, hunkId: null, lineIds: [] } }
      }
    }
    if (operation === 'worktrees' && review && review.ownerId === ctx.ownerId && review.target === JSON.stringify(ctx.target)
      && review.snapshotId === before.snapshotId && sameSource(source, review.source)) review.registeredBranch = currentRegisteredBranch
    if (operation === 'status') { selectionReview = undefined }
    if (operation === 'status') review = { source, snapshotId: before.snapshotId, ownerId: ctx.ownerId, target: JSON.stringify(ctx.target), complete: before.files.length <= NATIVE_GIT_FILE_LIMIT
      && Buffer.byteLength(JSON.stringify(before.files), 'utf8') <= NATIVE_GIT_DIFF_BYTES }
    return result
  }
  return {
    domain: 'git', operations: NATIVE_P4_GIT_OPERATIONS, parse: parseNativeP4GitArgs,
    execute(operation, args, ctx) {
      assertLive(ctx)
      if (pending) throw new Error('Git operation pending')
      const call = run(operation, args, ctx)
      pending = call
      void call.finally(() => { if (pending === call) pending = undefined }).catch(() => {})
      return call
    },
    retire() { retired = true; review = undefined; selectionReview = undefined },
    async shutdown() { retired = true; await pending?.catch(() => {}) }
  }
}
