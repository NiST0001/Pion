import { createHash, randomUUID } from 'node:crypto'
import { isAbsolute, resolve } from 'node:path'
import { Buffer } from 'node:buffer'
import type { GitService } from '../../../main/git-service'
import type { BranchInfo, GitWorkspaceSnapshot } from '../../../shared/types'
import { NATIVE_P4_GIT_OPERATIONS, isNativeGitConflictMutation, parseNativeP4GitArgs,
  type NativeGitSource, type NativeGitDiff, type NativeGitHistory, type NativeGitSelectionArgs, type NativeGitMutationArgs, type NativeGitWorktreeArgs,
  type NativeGitWorktreeOperation, type NativeGitConflict, type NativeGitConflictArgs, type NativeGitOperationArgs,
  type NativeGitResolveConflictArgs, type NativeGitConflictMutation, type NativeGitConflictMutationResult } from '../../../shared/desktop-protocol/native-p4-git'
import type { NativeBusinessContext, NativeBusinessDomain } from './types'

export interface NativeP4GitPorts {
  /** Composition must positively verify no-lazy-fetch and no optional index writes
   * for status/diff as well as history. Missing proof keeps the entire domain closed. */
  assertOfflineReads?(): void
  git: Pick<GitService, 'getStatus' | 'getDiff' | 'getCommitTree'>
  historySnapshot?(cwd: string): Promise<{ root: string; revision: string }>
  /** Strict local metadata receipt, including root directory identity and Git
   * registration/refs/index/dirty source revision. Errors propagate, never synthesize
   * an empty repo or listBranchInfos' non-Git fallback. No SDK/open/fetch/auth. */
  captureSource(cwd: string): Promise<NativeGitSource>
  /** Use original read service with strict successful registration provenance. */
  listWorktrees(cwd: string): Promise<BranchInfo[]>
  mutationsAvailable?(cwd: string): boolean
  mutate?(operation: 'stage' | 'unstage' | 'commit' | 'discard', args: NativeGitMutationArgs, assertCaptured: () => void): Promise<unknown>
  applySelection?(args: NativeGitSelectionArgs, assertCaptured: () => void): Promise<unknown>
  readConflict?(cwd: string, args: NativeGitConflictArgs, assertCaptured: () => void): ReturnType<GitService['readConflict']>
  mutateConflict?(cwd: string, intent: NativeGitConflictIntent, assertCaptured: () => void): Promise<NativeGitConflictWrite>
  publishConflictSnapshot?(snapshot: GitWorkspaceSnapshot): void
  worktreesAvailable?(cwd: string): boolean
  mutateWorktree?(operation: NativeGitWorktreeOperation, args: NativeGitWorktreeArgs, ownerId: number, assertCaptured: () => void): Promise<unknown>
}
export type NativeGitConflictIntent =
  | { operation: 'resolveConflict'; args: NativeGitResolveConflictArgs }
  | { operation: Exclude<NativeGitConflictMutation, 'resolveConflict'>; args: NativeGitOperationArgs; active: Exclude<GitWorkspaceSnapshot['operation'], 'none'> }

export type NativeGitConflictWrite = { outcome: 'completed'; snapshot: GitWorkspaceSnapshot }
  | { outcome: 'completed-review-unavailable' } | { outcome: 'temporary-cleanup-unconfirmed' }

function projectConflict(source: NativeGitSource, snapshotId: string, conflict: Awaited<ReturnType<GitService['readConflict']>>, complete: boolean): NativeGitConflict {
  const ordinary = Object.values(conflict.stageModes).every(mode => mode === null || mode === '100644' || mode === '100755')
  const result: NativeGitConflict = { ...source, snapshotId, path: conflict.path, binary: conflict.binary, stages: conflict.stages,
    stageModes: conflict.stageModes, base: null, ours: null, theirs: null, working: null, truncated: conflict.truncated,
    reviewReceipt: complete && ordinary && !conflict.binary && !conflict.truncated && conflict.working !== undefined ? randomUUID() : null }
  if (result.binary) return result
  for (const key of ['base', 'ours', 'theirs', 'working'] as const) {
    result[key] = conflict[key] ?? null
  }
  return result
}

const sameSource = (a: NativeGitSource, b: NativeGitSource): boolean =>
  a.root === b.root && a.stamp === b.stamp && a.revision === b.revision
function assertSource(s: NativeGitSource, cwd: string): void {
  if (s.root !== cwd || !s.stamp || !s.revision) throw new Error('Unverified Git repository source')
}
function sameSnapshot(a: GitWorkspaceSnapshot, b: GitWorkspaceSnapshot): boolean {
  return a.root === b.root && a.snapshotId === b.snapshotId && a.head === b.head && a.branch === b.branch && a.operation === b.operation
}
/** Review and confirmed writes. A timeout/retirement never frees an in-flight service call.
 * Composition retains service shutdown ownership; this domain only drains its calls. */
export function createNativeP4GitDomain(ports: NativeP4GitPorts): NativeBusinessDomain {
  let retired = false
  const pending = new Map<string, Promise<unknown>>()
  // Only a successfully published review can authorize writes. Consume before
  // invoking; command failure/unknown/late completion never revives its receipt.
  let review: { source: NativeGitSource; snapshot: GitWorkspaceSnapshot; ownerId: number; target: string; complete: boolean; registeredBranch?: string } | undefined
  let selectionReview: { args: NativeGitSelectionArgs; ownerId: number; target: string; hunks: Map<string, Set<string>> } | undefined
  let conflictReview: { status: NonNullable<typeof review>; path: string; receipt: string } | undefined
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
    // Change hints never issue or consume review/selection/preview receipts.
    if (operation === 'changes' && 'view' in args) {
      if (args.view === 'history') {
        const { root, revision } = await (ports.historySnapshot?.(cwd) ?? ports.git.getCommitTree(cwd))
        assertLive(ctx)
        return { root, revision }
      }
      if (args.view === 'worktrees') {
        const worktrees = await ports.listWorktrees(cwd)
        assertLive(ctx)
        return { root: cwd, worktrees, worktreeMutationsEnabled: Boolean(ports.worktreesAvailable?.(cwd)) }
      }
      const { root, snapshotId, operation: state } = await ports.git.getStatus(cwd)
      assertLive(ctx)
      return { root, snapshotId, operation: state, mutationsEnabled: Boolean(ports.mutationsAvailable?.(cwd)) }
    }
    if (operation === 'history' && 'cursor' in args) {
      // The original commit tree verifies its graph revision around each page.
      // The index and dirty/ignored files are only sources for workspace review.
      const page = await ports.git.getCommitTree(cwd, args.cursor ?? undefined); assertLive(ctx)
      if (page.root !== cwd || (args.cursor && page.revision !== args.cursor.revision)) throw new Error('Git history source changed')
      // Keep the display envelope, with graph-only identity distinct from write review.
      return { root: page.root, stamp: 'commit-tree', revision: page.revision, snapshotId: page.revision, page } satisfies NativeGitHistory
    }
    if ((operation === 'readConflict' || isNativeGitConflictMutation(operation)) && (!('root' in args) || args.root !== cwd)) {
      throw new Error('Git conflict review stale; refresh status')
    }
    if (operation === 'applySelection' && 'action' in args) {
      const captured = selectionReview; selectionReview = undefined; review = undefined; conflictReview = undefined
      if (!captured || captured.ownerId !== ctx.ownerId || captured.target !== JSON.stringify(ctx.target)
        || args.root !== cwd
        || captured.args.snapshotId !== args.snapshotId || captured.args.path !== args.path
        || captured.args.reviewReceipt !== args.reviewReceipt || captured.args.patchDigest !== args.patchDigest
        || captured.args.patchBytes !== args.patchBytes
        || (args.action === 'unstage') !== (captured.args.action === 'unstage')
        || (args.hunkId !== null ? !captured.hunks.has(args.hunkId) : args.lineIds.some(id => ![...captured.hunks.values()].some(ids => ids.has(id))))) throw new Error('Git selection review stale; refresh diff')
      if (!ports.applySelection || !ports.mutationsAvailable?.(cwd)) throw new Error('Git selection unavailable')
      return ports.applySelection(args, () => assertLive(ctx))
    }
    // A new preview retires the previous token even if the readback fails.
    // One write attempt consumes the captured status and token before its first read.
    const conflictWrite = isNativeGitConflictMutation(operation)
    const preview = conflictReview, capturedStatus = review
    if (operation === 'readConflict' || operation === 'status' || conflictWrite) conflictReview = undefined
    if (conflictWrite) { review = undefined; selectionReview = undefined }
    const ordinaryWrite = ['stage', 'unstage', 'commit', 'discard', 'applySelection', 'createWorktree', 'deleteWorktree', 'renameBranch'].includes(operation)
    const source = ordinaryWrite ? (capturedStatus?.source ?? selectionReview?.args ?? args as NativeGitSource) : await ports.captureSource(cwd)
    assertLive(ctx); assertSource(source, cwd)
    // Ordinary writes use the review already shown to this owner. The original
    // service rechecks the actual paths/patch or explicit commit/discard target.
    if (ordinaryWrite && !capturedStatus && operation !== 'applySelection') throw new Error('Git review stale; refresh review')
    const before = ordinaryWrite && capturedStatus ? capturedStatus.snapshot : await ports.git.getStatus(cwd)
    assertLive(ctx)
    if (before.root !== cwd) throw new Error('Git root differs from selected cwd')
    let result: unknown
    let currentRegisteredBranch: string | undefined
    let inspected: NativeGitConflict | undefined
    const matchesReview = (captured: typeof review, request: NativeGitOperationArgs | NativeGitConflictArgs) =>
      captured && captured.ownerId === ctx.ownerId && captured.target === JSON.stringify(ctx.target)
      && request.snapshotId === before.snapshotId && sameSnapshot(captured.snapshot, before)
      && sameSource(captured.source, source) && sameSource(request, source)
    if (conflictWrite && 'root' in args && 'confirmed' in args) {
      if (!capturedStatus?.complete || !matchesReview(capturedStatus, args)) throw new Error('Git conflict review stale; refresh status')
      if (!ports.mutateConflict || !ports.mutationsAvailable?.(cwd)) throw new Error('Git mutation gates unavailable')
      let intent: NativeGitConflictIntent
      if (operation === 'resolveConflict' && 'strategy' in args) {
        if (!before.files.some(file => file.path === args.path && file.conflicted)) throw new Error('Git conflict path stale')
        if (args.strategy === 'content' && (preview?.status !== capturedStatus || preview.path !== args.path || preview.receipt !== args.reviewReceipt)) {
          throw new Error('Manual resolution requires a complete text conflict preview')
        }
        intent = { operation, args }
      } else if (operation !== 'resolveConflict' && before.operation !== 'none') {
        if (operation === 'continueOperation' && before.conflictCount) throw new Error('Unresolved Git conflicts remain')
        intent = { operation, args, active: before.operation }
      } else throw new Error('No matching Git operation')
      const returned = await ports.mutateConflict(cwd, intent, () => assertLive(ctx))
      const unavailable = { outcome: 'completed-review-unavailable', changed: null, refreshRequired: true } satisfies NativeGitConflictMutationResult
      if (returned.outcome === 'completed-review-unavailable') return unavailable
      if (returned.outcome === 'temporary-cleanup-unconfirmed') {
        assertLive(ctx)
        if (intent.operation !== 'resolveConflict' || intent.args.strategy !== 'content') throw new Error('Unexpected conflict cleanup receipt')
        return { outcome: returned.outcome, changed: null, refreshRequired: true } satisfies NativeGitConflictMutationResult
      }
      try {
        assertLive(ctx)
        const afterSource = await ports.captureSource(cwd); assertLive(ctx); assertSource(afterSource, cwd)
        const after = await ports.git.getStatus(cwd); assertLive(ctx)
        const verified = await ports.captureSource(cwd); assertLive(ctx); assertSource(verified, cwd)
        if (afterSource.stamp !== source.stamp || !sameSource(afterSource, verified) || !sameSnapshot(returned.snapshot, after)) return unavailable
        const changed = !sameSnapshot(before, after) || !sameSource(source, afterSource)
        if (changed) ports.publishConflictSnapshot?.(after)
        return { outcome: 'completed', changed, refreshRequired: true } satisfies NativeGitConflictMutationResult
      } catch { return unavailable }
    }
    if ((operation === 'createWorktree' || operation === 'deleteWorktree' || operation === 'renameBranch') && 'branch' in args) {
      const captured = review; review = undefined; selectionReview = undefined; conflictReview = undefined
      if (!captured || captured.ownerId !== ctx.ownerId || captured.target !== JSON.stringify(ctx.target)
        || args.root !== cwd || args.snapshotId !== captured.snapshot.snapshotId) throw new Error('Worktree review stale; refresh status')
      if (operation === 'renameBranch' && (args.cwd !== cwd || before.branch !== args.branch)) throw new Error('Rename target differs from the selected branch')
      if (!ports.mutateWorktree || !ports.worktreesAvailable?.(cwd)) throw new Error('Worktree lifecycle unavailable')
      return ports.mutateWorktree(operation, args, ctx.ownerId, () => assertLive(ctx))
    }
    if (['stage', 'unstage', 'commit', 'discard'].includes(operation) && 'paths' in args) {
      const captured = review
      review = undefined; selectionReview = undefined; conflictReview = undefined
      if (!captured || (operation === 'commit' && !captured.complete) || captured.ownerId !== ctx.ownerId || captured.target !== JSON.stringify(ctx.target) || args.root !== cwd || args.snapshotId !== captured.snapshot.snapshotId
        || ((operation === 'commit' || operation === 'discard') && before.snapshotId !== args.snapshotId)) throw new Error('Git mutation review stale; refresh review')
      if (!ports.mutate || !ports.mutationsAvailable?.(cwd)) throw new Error('Git mutation gates unavailable')
      if (operation === 'commit' && (before.operation !== 'none' || before.conflictCount)) throw new Error('Git operation/conflicts require dedicated resolution')
      if (args.paths.length) {
        const allowed = new Set(before.files.filter(file => !file.conflicted
          && (operation === 'unstage' ? file.staged : file.unstaged)).map(file => file.path))
        if (args.paths.some(path => !allowed.has(path))) throw new Error('Git mutation paths stale')
      }
      if (operation === 'commit' && !before.stagedCount) throw new Error('Git staged changes required')
      return ports.mutate(operation as 'stage' | 'unstage' | 'commit' | 'discard', { ...args, snapshotId: before.snapshotId }, () => assertLive(ctx))
    }
    if (operation === 'status') {
      const files = before.files.map(file => ({ ...file }))
      result = { ...source, snapshotId: before.snapshotId, branch: before.branch, head: before.head,
        operation: before.operation, files, totalFiles: before.files.length,
        truncated: files.length !== before.files.length,
        mutationsEnabled: Boolean(ports.mutationsAvailable?.(cwd)) }
    } else if (operation === 'readConflict' && 'root' in args && 'path' in args) {
      if (!matchesReview(review, args) || !before.files.some(file => file.path === args.path && file.conflicted)) throw new Error('Git conflict review stale; refresh status')
      if (!ports.readConflict) throw new Error('Original Git conflict service unavailable')
      const conflict = await ports.readConflict(cwd, args, () => assertLive(ctx)); assertLive(ctx)
      if (conflict.path !== args.path) throw new Error('Git conflict path changed')
      inspected = projectConflict(source, before.snapshotId, conflict, Boolean(review?.complete))
      result = inspected
    } else if (operation === 'diff' && 'scope' in args) {
      selectionReview = undefined
      if (args.snapshotId !== before.snapshotId || args.stamp !== source.stamp || args.revision !== source.revision || !before.files.some(f => f.path === args.path)) throw new Error('Git snapshot stale; refresh review')
      const diff = await ports.git.getDiff(cwd, args.path, args.scope); assertLive(ctx)
      if (diff.snapshotId !== before.snapshotId || diff.path !== args.path || diff.scope !== args.scope) throw new Error('Git diff source changed')
      const lines: NativeGitDiff['lines'] = []
      let totalLines = 0
      for (const hunk of diff.hunks) {
        for (const line of [{ kind: 'meta' as const, text: hunk.header }, ...hunk.lines]) {
          totalLines++
          lines.push({ id: 'id' in line ? line.id : hunk.id, hunkId: hunk.id, kind: line.kind, text: line.text,
            ...('oldLine' in line && line.oldLine !== undefined ? { oldLine: line.oldLine } : {}),
            ...('newLine' in line && line.newLine !== undefined ? { newLine: line.newLine } : {}) })
        }
      }
      const patchBytes = Buffer.byteLength(diff.rawPatch, 'utf8')
      const patchDigest = createHash('sha256').update(diff.rawPatch).digest('hex')
      const file = before.files.find(f => f.path === args.path)!
      const selectable = patchBytes > 0 && diff.selectable && !diff.binary
        && !diff.oldPath && !['renamed', 'copied', 'untracked'].includes(file.kind) && !file.conflicted
        && Boolean(ports.applySelection && ports.mutationsAvailable?.(cwd))
      result = { ...source, snapshotId: before.snapshotId, path: args.path, scope: args.scope,
        binary: diff.binary, lines, totalLines, truncated: false, selectable, patchDigest, patchBytes,
        reviewReceipt: selectable ? randomUUID() : null }
    } else if (operation === 'worktrees') {
      const worktrees = await ports.listWorktrees(cwd); assertLive(ctx)
      if (!worktrees.some(w => w.cwd === cwd) || worktrees.some(w => !isAbsolute(w.cwd) || resolve(w.cwd) !== w.cwd)
        || new Set(worktrees.map(w => w.cwd)).size !== worktrees.length) throw new Error('Unverified worktree registration')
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
      && review.snapshot.snapshotId === before.snapshotId && sameSource(source, review.source)) review.registeredBranch = currentRegisteredBranch
    if (operation === 'status') {
      selectionReview = undefined; conflictReview = undefined
      review = { source, snapshot: { ...before }, ownerId: ctx.ownerId, target: JSON.stringify(ctx.target), complete: true }
    }
    // The same opaque token is returned by G1. A dropped reply leaves no
    // callable capability, and newer previews/retirement never reuse its token.
    if (inspected?.reviewReceipt && review) conflictReview = { status: review, path: inspected.path, receipt: inspected.reviewReceipt }
    return result
  }
  return {
    domain: 'git', operations: NATIVE_P4_GIT_OPERATIONS,
    execute(operation, args, ctx) {
      assertLive(ctx)
      // Graph pages and change hints never read or replace mutation receipts.
      const lane = operation === 'history' || operation === 'changes' ? operation : 'review'
      if (pending.has(lane)) throw new Error('Git operation pending')
      const call = run(operation, args, ctx)
      pending.set(lane, call)
      const release = () => pending.delete(lane)
      void call.then(release, release)
      return call
    },
    retire() { retired = true; review = undefined; selectionReview = undefined; conflictReview = undefined },
    async shutdown() { retired = true; await Promise.allSettled(pending.values()) }
  }
}
