import { isAbsolute, resolve } from 'node:path'
import type { AgentBridge } from '../../../main/agent/agent-bridge'
import type { NativeWorktreeLifecyclePort } from './worktrees'

/** Instrumented original helpers are provided by native-p4-worktree-helper.
 * Composition must explicitly inject its owned runner/lifecycle scope. */
export const NATIVE_WORKTREE_SOURCE_BLOCKERS: readonly string[] = Object.freeze([])

/** A composition-owned adapter for INSTRUMENTED original helpers. Merely
 * awaiting Bridge.createBranch/deleteBranch supplies no filesystem receipt.
 * Implementations must install the strict scoped read/mutation runners, bind
 * mainRoot/registry/expectedHead at original admission, call beforeFirstWrite
 * at the first metadata write and each admitted non-force Git write, preserve
 * original BranchDelete gates/partial effects, and drain actual FS/stdio.
 * createNativeWorktreeHelperScope supplies that adapter without service ownership. */
export interface NativeWorktreeHelperScope {
  assertReady(cwd: string): void
  run(
    request: Parameters<NativeWorktreeLifecyclePort['run']>[0],
    original: Pick<AgentBridge, 'createBranch' | 'deleteBranch'>,
    assertExternalIdle: () => void | Promise<void>
  ): ReturnType<NativeWorktreeLifecyclePort['run']>
}

/** Pure composition entry. Missing original-helper instrumentation explicitly
 * disables this capability before invoking any Bridge method or FS operation.
 * Terminal configuration is explicit; native Node currently supplies disabled.
 * Verification/Agent/PTY services remain owned by composition. */
export function createNativeP4WorktreeSource(options: {
  bridge: Pick<AgentBridge, 'assertNativeGitMutationReady' | 'createBranch' | 'deleteBranch'>
  assertExternalIdle(cwd: string): void | Promise<void>
  assertCurrent(): void
  terminal: NativeWorktreeLifecyclePort['terminal']
  helperScope?: NativeWorktreeHelperScope
}): NativeWorktreeLifecyclePort {
  const assertReady = (cwd: string): void => {
    options.assertCurrent()
    options.bridge.assertNativeGitMutationReady(cwd)
    if (!options.helperScope) throw new Error('Native worktree helper scope was not injected')
    options.helperScope.assertReady(cwd)
  }
  return {
    terminal: options.terminal,
    assertReady,
    run: async request => {
      assertReady(request.args.root)
      const assertExternalIdle = async (): Promise<void> => {
        options.assertCurrent(); request.assertCurrent()
        for (const cwd of new Set([request.args.root, request.mainRoot, ...(request.args.cwd ? [request.args.cwd] : [])])) await options.assertExternalIdle(cwd)
        if (options.terminal.kind === 'enabled') await options.terminal.assertIdle(request.args.cwd ?? request.args.root)
        options.assertCurrent(); request.assertCurrent()
      }
      const roots = request.registry.filter(branch => branch.isMain)
      if (!isAbsolute(request.mainRoot) || resolve(request.mainRoot) !== request.mainRoot
        || roots.length !== 1 || roots[0].cwd !== request.mainRoot
        || !request.registry.some(branch => branch.cwd === request.args.root)
        || !/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(request.expectedHead)
        || (request.operation === 'deleteWorktree' && !request.registry.some(branch => branch.cwd === request.args.cwd
          && branch.gitBranch === request.args.branch && !branch.isMain))
        || (request.operation === 'renameBranch' && (request.args.cwd !== request.args.root || !request.args.newBranch
          || !request.registry.some(branch => branch.cwd === request.args.root && branch.gitBranch === request.args.branch)))) throw new Error('Native worktree captured source identity invalid')
      await assertExternalIdle()
      const scopedRequest: typeof request = { ...request,
        registry: request.registry.map(branch => Object.freeze({ ...branch })),
        beforeFirstWrite: async () => {
          await assertExternalIdle()
          await request.beforeFirstWrite()
          options.assertCurrent(); request.assertCurrent()
        },
        assertCurrent: () => { options.assertCurrent(); request.assertCurrent() }
      }
      // The original deletion helper owns its reservation: re-entering the
      // public Agent idle guard inside that reservation would reject itself.
      // The scope must retain original dynamic BranchDelete gates instead.
      const result = await options.helperScope!.run(scopedRequest, options.bridge, assertExternalIdle)
      if (result.closeReceipt !== 'fs-and-child-stdio-closed') throw new Error('Native worktree actual close unknown')
      // Return the original effects even if publication owner retired afterward.
      return result
    }
  }
}
