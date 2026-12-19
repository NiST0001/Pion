import { gitExecutable } from '../../../main/external-tools'
import { randomUUID } from 'node:crypto'
import type { FileHandle } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import type { CommandRunner } from '../../../main/command-runner'
import { renameGitBranch, withScopedWorktreeRunner, type NativeWorktreeHooks } from '../../../main/git'
import type { ReadonlyGitRunner } from '../../../main/git/process'
import type { NativeWorktreeHelperScope } from './worktree-source'

const ENV = Object.freeze({ GIT_NO_LAZY_FETCH: '1', GIT_NO_REPLACE_OBJECTS: '1', GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0', GIT_PAGER: 'cat', GIT_LITERAL_PATHSPECS: '1' })
const CONFIG = ['--no-lazy-fetch', '--no-pager', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', '-c', 'core.hooksPath=/dev/null']
export async function worktreeCommand(runner: Pick<CommandRunner, 'run'>, cwd: string, args: string[],
  timeoutMs?: number, heldCommands?: Set<Promise<unknown>>) {
  const checkIgnore = args[0] === 'check-ignore'
  let stdout = '', stderr = ''
  // Synchronous and asynchronous runner failures settle this invocation.
  const command = Promise.resolve().then(() => runner.run(`native-worktree-${randomUUID()}`, {
    executable: gitExecutable(), args: [...CONFIG, ...(args[0] === 'status' ? ['-c', 'diff.ignoreSubmodules=all'] : []), ...args], cwd,
    inheritEnv: false,
    env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, LANG: 'C.UTF-8',
      GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: process.platform === 'win32' ? 'NUL' : '/dev/null', ...ENV,
      // check-ignore accepts a pathname, and rejects literal pathspec mode.
      GIT_LITERAL_PATHSPECS: checkIgnore ? '0' : ENV.GIT_LITERAL_PATHSPECS },
    timeoutMs
  }, chunk => {
    if (chunk.stream === 'stdout') stdout += chunk.text
    else stderr += chunk.text
  }))
  heldCommands?.add(command)
  let result: Awaited<typeof command>
  try { result = await command }
  finally { heldCommands?.delete(command) }
  if (result.closeReceipt?.version !== 1 || result.closeReceipt.boundary !== 'child-and-stdio-closed') {
    throw new Error('Native worktree child close receipt unavailable')
  }
  const ok = !result.cancelled && !result.timedOut && !result.signal && !result.spawnError && result.exitCode === 0
  return { result, stdout, stderr, ok }
}

const FILTER = ['config', '--null', '--name-only', '--get-regexp', '^filter\\..*\\.(clean|smudge|process|required)$']
const same = (a: readonly string[], b: readonly string[]): boolean => JSON.stringify(a) === JSON.stringify(b)
/** Legacy hook failure identity; completion stays with the original Promise. */
export class NativeWorktreeHookCloseUnknown extends Error {}
type WorktreeRequest = Parameters<NativeWorktreeHelperScope['run']>[0]
interface ClosedFailureFacts { readonly writeAttempted: boolean; readonly worktreeRemoved: boolean }
const closedFailures = new WeakMap<object, { request: WorktreeRequest; facts: ClosedFailureFacts }>()
/** Private object identity, bound to this exact invocation's captured args. No payload/JSON receipt. */
export function takeNativeWorktreeClosedFailure(error: unknown, request: Pick<WorktreeRequest, 'args' | 'operation' | 'ownerId'>): ClosedFailureFacts | undefined {
  if (!(error instanceof Error)) return
  const receipt = closedFailures.get(error)
  if (!receipt || receipt.request.args !== request.args || receipt.request.operation !== request.operation || receipt.request.ownerId !== request.ownerId) return
  closedFailures.delete(error)
  return receipt.facts
}

/** Actual operations retain their original command Promise and mutation lease.
 * Returned failures settle locally; shutdown waits for the real pending set. */
export function createNativeWorktreeHelperScope(options: {
  runner: Pick<CommandRunner, 'run'>
  assertCurrent(): void
  assertMutationReady(cwd: string): void
  withMutation<T>(cwd: string, operation: () => Promise<T>): Promise<T>
}): NativeWorktreeHelperScope & { shutdown(): Promise<void>; readonly actualPending: boolean } {
  const pending = new Set<Promise<unknown>>()
  const heldHandles = new Set<FileHandle>()
  const heldCommands = new Set<Promise<unknown>>()
  const live = (): void => {
    options.assertCurrent()
  }
  return {
    get actualPending() { return pending.size > 0 || heldHandles.size > 0 },
    assertReady(cwd) { live(); options.assertMutationReady(cwd) },
    async shutdown() { await Promise.allSettled([...pending]) },
    run(request, original, assertExternalIdle) {
      live()
      let candidate: Error | undefined
      let facts: ClosedFailureFacts | undefined
      const operation = options.withMutation(request.args.root, async () => {
        let firstWrite = false
        let writeAttempted = false
        let removed = false
        let createdCwd: string | undefined
        try {
        const allowedRoots = new Set([request.mainRoot, request.args.root, ...(request.args.cwd ? [request.args.cwd] : [])])
        const check = (): void => { live(); request.assertCurrent() }
        const newName = request.operation === 'renameBranch' ? request.args.newBranch : undefined
        if (request.operation === 'renameBranch' && (!newName || request.args.cwd !== request.args.root)) throw new Error('Invalid native branch rename target')
        let renameClosed = false
        const execute: ReadonlyGitRunner = async (cwd, args, processOptions) => {
          check()
          if (!allowedRoots.has(cwd) || resolve(cwd) !== cwd || processOptions.input !== undefined || processOptions.env !== undefined) throw new Error('Worktree helper scope escaped')
          const name = request.args.branch
          const ref = `refs/heads/${name}`
          const checkIgnore = same(args, ['check-ignore', '--quiet', '--no-index', '--', '.pion-worktrees/'])
          const renameRead = newName !== undefined && cwd === request.args.root && (
            same(args, ['check-ref-format', '--branch', newName]) || same(args, ['show-ref', '--verify', '--quiet', ref])
            || same(args, ['rev-parse', '--verify', `refs/heads/${newName}`]))
          const read = renameRead || same(args, ['worktree', 'list', '--porcelain', '-z'])
            || same(args, ['check-ref-format', '--branch', name])
            || same(args, ['branch', '--show-current'])
            || same(args, ['symbolic-ref', '--quiet', 'HEAD'])
            || same(args, ['rev-parse', '--show-toplevel'])
            || same(args, ['rev-parse', '--show-superproject-working-tree'])
            || same(args, ['rev-parse', '--path-format=absolute', '--git-common-dir'])
            || same(args, ['rev-parse', '--path-format=absolute', '--git-path', 'info/exclude'])
            || same(args, ['rev-parse', '--verify', 'HEAD'])
            || same(args, ['rev-parse', '--verify', ref])
            || checkIgnore
            || same(args, FILTER)
          const add = request.operation === 'createWorktree' && cwd === request.args.root
            && args.length === 6 && same(args.slice(0, 4), ['worktree', 'add', '-b', name])
            && dirname(args[4]) === join(request.mainRoot, '.pion-worktrees') && resolve(args[4]) === args[4]
            && args[5] === request.expectedHead
          const remove = request.operation === 'deleteWorktree' && cwd === request.mainRoot
            && same(args, ['worktree', 'remove', '--', request.args.cwd!])
          const branchDelete = request.operation === 'deleteWorktree' && cwd === request.mainRoot
            && same(args, ['branch', '-d', '--', name])
          const rename = newName !== undefined && cwd === request.args.root && same(args, ['branch', '-m', name, newName])
          if (!read && !add && !remove && !branchDelete && !rename) throw new Error('Unsupported original worktree helper argv')
          if (add || remove || branchDelete) { await guard(); writeAttempted = true }
          if (rename) {
            if (writeAttempted) throw new Error('Branch rename already admitted')
            await request.beforeFirstWrite()
            await guard()
            check(); options.assertMutationReady(cwd); options.assertMutationReady(request.mainRoot)
            writeAttempted = true
          }
          // Explicitly refuse repositories with custom conversion programs. No
          // hook/filter/submodule/network fallback is available in this scope.
          if (add || args[0] === 'status') {
            const configured = await execute(cwd, FILTER, { allowExitCodes: [0, 1] })
            if (configured.length) throw new Error('Native worktree custom filters unsupported')
          }
          const { result, stdout, stderr, ok } = await worktreeCommand(options.runner, cwd, args, processOptions.timeoutMs, heldCommands)
          if (remove && ok) removed = true
          if (add && ok) createdCwd = args[4]
          if (rename && ok) renameClosed = true
          if (result.cancelled || result.timedOut || result.signal || result.spawnError
            || (newName !== undefined && !rename && stderr.length > 0)
            || stdout.includes('\ufffd') || stderr.includes('\ufffd') || (!ok && !(processOptions.allowExitCodes ?? []).includes(result.exitCode ?? -1))) {
            throw Object.assign(new Error('Original worktree helper command failed; refresh required'), { code: result.exitCode, stdout, stderr })
          }
          return Buffer.from(stdout)
        }
        const line = async (cwd: string, args: string[]): Promise<string> => (await execute(cwd, args, {})).toString('utf8').replace(/\r?\n$/, '')
        const assertExpectedHead = async (): Promise<void> => {
          if (request.operation === 'createWorktree'
            && await line(request.args.root, ['rev-parse', '--verify', 'HEAD']) !== request.expectedHead) throw new Error('Native worktree requested HEAD changed')
        }
        const guard = async (): Promise<void> => {
          check(); options.assertMutationReady(request.args.root); options.assertMutationReady(request.mainRoot)
          await assertExternalIdle()
          check()
        }
        const hooks: NativeWorktreeHooks = {
          expectedHead: request.expectedHead,
          async beforeFirstWrite() {
            if (firstWrite) return
            await request.beforeFirstWrite()
            firstWrite = true
          },
          async beforeEachWrite() { await guard(); writeAttempted = true },
          assertExpectedHead,
          opened(file) { heldHandles.add(file) },
          closed(file) { heldHandles.delete(file) },
          unknownClose(file, error): never {
            heldHandles.delete(file)
            throw error
          }
        }
        return await withScopedWorktreeRunner(execute, async () => {
            await guard()
            await assertExpectedHead()
            if (request.operation === 'createWorktree') {
              let branch: Awaited<ReturnType<typeof original.createBranch>>
              try { branch = await original.createBranch(request.args.root, request.args.branch, hooks) }
              catch (error) {
                if (!createdCwd) throw error
                branch = { cwd: createdCwd, name: request.args.branch, gitBranch: request.args.branch, isMain: false }
              }
              if (heldHandles.size || heldCommands.size) throw new Error('Metadata close unavailable')
              return { operation: request.operation, outcome: 'completed' as const, cwd: branch.cwd, branch: request.args.branch,
                worktree: 'created' as const, branchState: 'created' as const, refreshRequired: true as const, closeReceipt: 'fs-and-child-stdio-closed' as const }
            }
            if (request.operation === 'renameBranch' && newName) {
              let verified = false
              try {
                // Reuse main's validation and non-force move of ref/reflog/config.
                // Its legacy list fallback supplies no native registration proof.
                await renameGitBranch(request.args.root, request.args.branch, newName)
                if (!renameClosed) throw new Error('Rename lacks successful child close')
                verified = true
              } catch (error) {
                if (!renameClosed) throw error
              }
              if (heldHandles.size || heldCommands.size) throw new Error('Branch rename close unavailable')
              return { operation: request.operation, outcome: verified ? 'completed' as const : 'completed-review-unavailable' as const,
                cwd: request.args.root, branch: request.args.branch, newBranch: newName, worktree: 'unchanged' as const,
                branchState: 'renamed' as const, refreshRequired: true as const, closeReceipt: 'fs-and-child-stdio-closed' as const }
            }
            const result = await original.deleteBranch({ projectCwd: request.mainRoot, cwd: request.args.cwd!, name: request.args.branch }, request.ownerId, assertExternalIdle, hooks)
            if (heldHandles.size || heldCommands.size) throw new Error('Metadata close unavailable')
            return { operation: request.operation, outcome: result.branchDeleted ? 'completed' as const : 'partial' as const,
              cwd: request.args.cwd!, branch: request.args.branch, worktree: result.worktreeRemoved ? 'removed' as const : 'unchanged' as const,
              branchState: result.branchDeleted ? 'removed' as const : 'unchanged' as const, refreshRequired: true as const, closeReceipt: 'fs-and-child-stdio-closed' as const }
        })
        } catch (error) {
          // The callback has actually settled. Preserve its cause and any known
          // partial removal; the outer owner decides the operation response.
          facts = Object.freeze({ writeAttempted, worktreeRemoved: removed })
          candidate = Object.assign(new Error(error instanceof Error ? error.message : String(error), { cause: error }), facts)
          throw candidate
        }
      }).catch(error => {
        // Publish only after the outer mutation/lease wrapper actually settles.
        // A failure before callback entry or a different wrapper failure has no receipt.
        if (candidate && error === candidate && facts && !heldHandles.size && !heldCommands.size) {
          closedFailures.set(candidate, { request, facts })
        }
        throw error
      })
      pending.add(operation)
      void operation.finally(() => pending.delete(operation)).catch(() => {})
      return operation
    }
  }
}
