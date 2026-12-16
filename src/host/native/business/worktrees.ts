import type { BranchInfo } from '../../../shared/types'
import type { NativeGitWorktreeArgs, NativeGitWorktreeOperation, NativeGitWorktreeResult } from '../../../shared/desktop-protocol/native-p4-git'

/** The review owner (Git panel or sidebar) supplies its confirmed target. */
export type WorktreeTarget = Omit<NativeGitWorktreeArgs, 'stamp' | 'revision' | 'snapshotId'>

/** Inject the composition's original Bridge lifecycle wrapper. No Git implementation
 * lives here. The wrapper owns original createBranch/deleteBranch and holds all
 * Agent and verification gates through actual exit/stdio/FS close. Native Node
 * currently has no PTY: this is an explicit configuration receipt, never an empty
 * synthetic list. An enabled terminal service must supply its real lifecycle gate.
 *
 * create: original GitHelpers checks canonical registered main root, captures the
 * selected cwd's HEAD (expectedHead), excludes .pion-worktrees in info/exclude and
 * creates from that HEAD, with beforeFirstWrite at actual admission.
 * delete: original Bridge.deleteBranch performs prepare/commit deletion with ownerId,
 * original selection incarnation, full ledger/queue/backend exit and external gate;
 * preserves non-force remove/-d, merged/ignored-clean/unique-commit/root checks.
 * Every helper command uses the host's actual-child-close runner. The lifecycle
 * owner holds pending helpers/FDs. Pre-helper rejection has no helper receipt;
 * only a positive receipt can publish confirmed effects.
 */
export interface NativeWorktreeLifecyclePort {
  terminal: { kind: 'disabled' } | { kind: 'enabled'; assertIdle(cwd: string): void | Promise<void> }
  assertReady(cwd: string): void
  run(request: {
    operation: NativeGitWorktreeOperation; args: WorktreeTarget
    ownerId: number; mainRoot: string; expectedHead: string; registry: readonly BranchInfo[]
    beforeFirstWrite(): Promise<void>; assertCurrent(): void
  }): Promise<NativeGitWorktreeResult & { closeReceipt: 'fs-and-child-stdio-closed' }>
}

/** A returned effects result lacked its required actual-close receipt. */
export class NativeWorktreeLifecycleCloseUnknown extends Error {}

export async function invokeNativeWorktreeLifecycle(
  port: NativeWorktreeLifecyclePort,
  request: Parameters<NativeWorktreeLifecyclePort['run']>[0]
): Promise<NativeGitWorktreeResult> {
  const target = request.args.cwd ?? request.args.root
  port.assertReady(request.args.root)
  if (port.terminal.kind === 'enabled') await port.terminal.assertIdle(target)
  request.assertCurrent()
  const result = await port.run(request)
  if (result?.closeReceipt !== 'fs-and-child-stdio-closed') throw new NativeWorktreeLifecycleCloseUnknown('Worktree lifecycle close unknown')
  if (request.operation === 'renameBranch') {
    if (result.operation !== 'renameBranch' || result.cwd !== target || result.branch !== request.args.branch
      || !request.args.newBranch || result.newBranch !== request.args.newBranch || result.refreshRequired !== true
      || !['completed', 'completed-review-unavailable'].includes(result.outcome)
      || result.worktree !== 'unchanged' || result.branchState !== 'renamed') throw new Error('Invalid branch rename effects receipt')
    const { closeReceipt: _, ...effects } = result
    return effects
  }
  if (result.operation !== request.operation || result.branch !== request.args.branch || result.refreshRequired !== true
    || !['completed', 'partial', 'unknown'].includes(result.outcome)
    || !['created', 'removed', 'unchanged', 'unknown'].includes(result.worktree)
    || !['created', 'removed', 'unchanged', 'unknown'].includes(result.branchState)
    || (request.operation === 'deleteWorktree' && result.cwd !== request.args.cwd)) throw new Error('Invalid worktree lifecycle effects receipt')
  // Keep exact partial effects even when owner publication is retired afterward.
  return { operation: result.operation, outcome: result.outcome, cwd: result.cwd, branch: result.branch,
    worktree: result.worktree, branchState: result.branchState, refreshRequired: true }
}
