import { randomUUID } from 'node:crypto'
import { lstat, realpath, type FileHandle } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import type { CommandRunner } from '../../../main/command-runner'
import { renameGitBranch, withScopedWorktreeRunner, type NativeWorktreeHooks } from '../../../main/git'
import { parseDeletionWorktrees } from '../../../main/git/branch-delete'
import type { ReadonlyGitRunner } from '../../../main/git/process'
import type { NativeWorktreeHelperScope } from './worktree-source'

const ENV = Object.freeze({ GIT_NO_LAZY_FETCH: '1', GIT_NO_REPLACE_OBJECTS: '1', GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0', GIT_PAGER: 'cat', GIT_LITERAL_PATHSPECS: '1' })
const CONFIG = ['--no-lazy-fetch', '--no-pager', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', '-c', 'core.hooksPath=/dev/null']
const FILTER = ['config', '--null', '--name-only', '--get-regexp', '^filter\\..*\\.(clean|smudge|process|required)$']
const same = (a: readonly string[], b: readonly string[]): boolean => JSON.stringify(a) === JSON.stringify(b)
const hash = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/
const RENAME_STATUS = ['status', '--porcelain=v1', '-z', '--untracked-files=all', '--ignore-submodules=none']
const HEAD_REFS = ['for-each-ref', '--format=%(refname)', 'refs/heads/']
const IN_PROGRESS = ['MERGE_HEAD', 'rebase-merge', 'rebase-apply', 'CHERRY_PICK_HEAD', 'REVERT_HEAD', 'sequencer', 'BISECT_START']
/** Conservative hook signal: this can only retain a lease, never certify closure. */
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

/** Unknown receipts retain the original handle/command Promise and mutation lease.
 * shutdown intentionally remains pending until a positive underlying close exists. */
export function createNativeWorktreeHelperScope(options: {
  runner: Pick<CommandRunner, 'run'>
  assertCurrent(): void
  assertMutationReady(cwd: string): void
  withMutation<T>(cwd: string, operation: () => Promise<T>): Promise<T>
}): NativeWorktreeHelperScope & { shutdown(): Promise<void>; readonly actualPending: boolean } {
  const pending = new Set<Promise<unknown>>()
  const heldHandles = new Set<FileHandle>()
  const heldCommands = new Set<Promise<unknown>>()
  let quarantined = false
  const never = new Promise<never>(() => {})
  const live = (): void => {
    options.assertCurrent()
    if (quarantined) throw new Error('Native worktree helper close unknown')
  }
  return {
    get actualPending() { return pending.size > 0 || heldHandles.size > 0 },
    assertReady(cwd) { live(); options.assertMutationReady(cwd) },
    async shutdown() { await Promise.allSettled([...pending]); if (heldHandles.size || quarantined) await never },
    run(request, original, assertExternalIdle) {
      live()
      let candidate: Error | undefined
      let facts: ClosedFailureFacts | undefined
      const operation = options.withMutation(request.args.root, async () => {
        let firstWrite = false
        let writeAttempted = false
        let closeUnknown = false
        let removed = false
        try {
        const allowedRoots = new Set([request.mainRoot, request.args.root, ...(request.args.cwd ? [request.args.cwd] : [])])
        const check = (): void => { live(); request.assertCurrent() }
        const identity = async (path: string): Promise<string> => {
          const stat = await lstat(path, { bigint: true })
          if (!stat.isDirectory() || stat.isSymbolicLink() || await realpath(path) !== path) throw new Error('Native worktree root identity invalid')
          return `${stat.dev}:${stat.ino}`
        }
        const rootIdentity = await identity(request.mainRoot)
        const requestedIdentity = await identity(request.args.root)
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
            || same(args, ['rev-parse', '--absolute-git-dir']) || same(args, HEAD_REFS) || same(args, RENAME_STATUS)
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
            || same(args, ['status', '--porcelain=v1', '-z', '--untracked-files=all', '--ignored=matching'])
            || checkIgnore
            || (args.length === 4 && args[0] === 'merge-base' && args[1] === '--is-ancestor' && hash.test(args[2]) && hash.test(args[3]))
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
            await assertRenameReady(cwd, name, newName!)
            check(); options.assertMutationReady(cwd); options.assertMutationReady(request.mainRoot)
            writeAttempted = true
          }
          // Explicitly refuse repositories with custom conversion programs. No
          // hook/filter/submodule/network fallback is available in this scope.
          if (add || args[0] === 'status') {
            const configured = await execute(cwd, FILTER, { allowExitCodes: [0, 1] })
            if (configured.length) throw new Error('Native worktree custom filters unsupported')
          }
          let stdout = '', stderr = '', bytes = 0
          // Include synchronous runner failures in the unknown-command boundary.
          const command = Promise.resolve().then(() => options.runner.run(`native-worktree-${randomUUID()}`, {
            executable: 'git', args: [...CONFIG, ...(args[0] === 'status' ? ['-c', 'diff.ignoreSubmodules=all'] : []), ...args], cwd,
            inheritEnv: false,
            env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, LANG: 'C.UTF-8',
              GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: process.platform === 'win32' ? 'NUL' : '/dev/null', ...ENV,
              // check-ignore accepts a pathname, and rejects literal pathspec mode.
              GIT_LITERAL_PATHSPECS: checkIgnore ? '0' : ENV.GIT_LITERAL_PATHSPECS },
            timeoutMs: processOptions.timeoutMs ?? 30_000
          }, chunk => {
            bytes += Buffer.byteLength(chunk.text)
            if (bytes > 4 * 1024 * 1024) throw new Error('Native worktree output budget exceeded')
            if (chunk.stream === 'stdout') stdout += chunk.text
            else stderr += chunk.text
          }))
          heldCommands.add(command)
          let result: Awaited<typeof command>
          try { result = await command } catch (error) {
            closeUnknown = quarantined = true
            pending.add(never)
            await never
            throw error
          }
          if (result.closeReceipt?.version !== 1 || result.closeReceipt.boundary !== 'child-and-stdio-closed') {
            closeUnknown = quarantined = true
            pending.add(never)
            await never
            throw new Error('Native worktree child close unknown')
          }
          heldCommands.delete(command)
          const ok = !result.cancelled && !result.timedOut && !result.signal && !result.spawnError && result.exitCode === 0
          if (remove && ok) removed = true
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
          if (await identity(request.mainRoot) !== rootIdentity || await identity(request.args.root) !== requestedIdentity) throw new Error('Native worktree root changed')
          if (await line(request.args.root, ['rev-parse', '--verify', 'HEAD']) !== request.expectedHead) throw new Error('Native worktree requested HEAD changed')
          const records = parseDeletionWorktrees((await execute(request.mainRoot, ['worktree', 'list', '--porcelain', '-z'], {})).toString('utf8'))
          if (records[0]?.path !== request.mainRoot || !records.some(record => record.path === request.args.root)) throw new Error('Native worktree registration changed')
          for (const captured of request.registry) {
            if (removed && captured.cwd === request.args.cwd) continue
            if (!records.some(record => record.path === captured.cwd && record.branch === captured.gitBranch && !record.locked && !record.prunable)) throw new Error('Native worktree captured registration changed')
          }
          if (await line(request.mainRoot, ['rev-parse', '--show-toplevel']) !== request.mainRoot) throw new Error('Native main root changed')
        }
        const guard = async (): Promise<void> => {
          check(); options.assertMutationReady(request.args.root); options.assertMutationReady(request.mainRoot)
          await assertExternalIdle()
          await assertExpectedHead()
          check(); options.assertMutationReady(request.args.root); options.assertMutationReady(request.mainRoot)
        }
        const registeredRename = async (cwd: string, branch: string): Promise<void> => {
          const records = parseDeletionWorktrees((await execute(cwd, ['worktree', 'list', '--porcelain', '-z'], {})).toString('utf8'))
          const matching = records.filter(record => record.branch === branch)
          if (records[0]?.path !== request.mainRoot || matching.length !== 1 || matching[0].path !== cwd
            || matching[0].head !== request.expectedHead || matching[0].detached || matching[0].locked || matching[0].prunable
            || await identity(cwd) !== requestedIdentity || await line(cwd, ['rev-parse', '--show-toplevel']) !== cwd
            || await line(cwd, ['symbolic-ref', '--quiet', 'HEAD']) !== `refs/heads/${branch}`
            || await line(cwd, ['rev-parse', '--verify', `refs/heads/${branch}`]) !== request.expectedHead) {
            throw new Error('Branch rename checkout/registration changed')
          }
        }
        const localRefs = async (cwd: string): Promise<string[]> => {
          const refs = (await execute(cwd, HEAD_REFS, {})).toString('utf8')
          const names = refs.slice(0, -1).split('\n')
          if (!refs.endsWith('\n') || names.some(ref => !/^refs\/heads\/[^\x00-\x20\x7f]+$/.test(ref))
            || new Set(names).size !== names.length) throw new Error('Local branch refs unavailable')
          return names
        }
        const assertRenameReady = async (cwd: string, oldName: string, newName: string): Promise<void> => {
          const gitDir = await line(cwd, ['rev-parse', '--absolute-git-dir'])
          const gitIdentity = await identity(gitDir)
          for (const marker of IN_PROGRESS) {
            try { await lstat(join(gitDir, marker)) }
            catch (error) {
              if ((error as NodeJS.ErrnoException).code === 'ENOENT') continue
              throw error
            }
            throw new Error('Finish the current Git operation before renaming')
          }
          if ((await execute(cwd, RENAME_STATUS, {})).length !== 0) throw new Error('Branch rename requires clean status')
          const refs = await localRefs(cwd)
          const oldRef = `refs/heads/${oldName}`, newRef = `refs/heads/${newName}`
          if (!refs.includes(oldRef) || refs.some(ref => ref === newRef || ref.startsWith(`${newRef}/`) || newRef.startsWith(`${ref}/`))) {
            throw new Error('Old branch missing or new branch conflicts with local refs')
          }
          await registeredRename(cwd, oldName)
          if (await identity(gitDir) !== gitIdentity || await line(cwd, ['rev-parse', '--absolute-git-dir']) !== gitDir) {
            throw new Error('Git metadata identity changed')
          }
        }
        const hooks: NativeWorktreeHooks = {
          expectedHead: request.expectedHead,
          async beforeFirstWrite() {
            if (firstWrite) return
            await guard(); await request.beforeFirstWrite(); await guard()
            firstWrite = true
          },
          async beforeEachWrite() { await guard(); writeAttempted = true },
          assertExpectedHead,
          opened(file) { heldHandles.add(file) },
          closed(file) { heldHandles.delete(file) },
          unknownClose(_file, error): never {
            closeUnknown = quarantined = true
            pending.add(never)
            throw error
          }
        }
        return await withScopedWorktreeRunner(execute, async () => {
            await guard()
            if (request.operation === 'createWorktree') {
              const branch = await original.createBranch(request.args.root, request.args.branch, hooks)
              if (heldHandles.size || heldCommands.size || closeUnknown) { await never; throw new Error('Unknown metadata close') }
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
                await registeredRename(request.args.root, newName)
                const refs = await localRefs(request.args.root)
                verified = refs.includes(`refs/heads/${newName}`) && !refs.includes(`refs/heads/${request.args.branch}`)
              } catch (error) {
                if (!renameClosed) throw error
              }
              if (heldHandles.size || heldCommands.size || closeUnknown) { await never; throw new Error('Unknown branch rename close') }
              return { operation: request.operation, outcome: verified ? 'completed' as const : 'completed-review-unavailable' as const,
                cwd: request.args.root, branch: request.args.branch, newBranch: newName, worktree: 'unchanged' as const,
                branchState: 'renamed' as const, refreshRequired: true as const, closeReceipt: 'fs-and-child-stdio-closed' as const }
            }
            const result = await original.deleteBranch({ projectCwd: request.mainRoot, cwd: request.args.cwd!, name: request.args.branch }, request.ownerId, assertExternalIdle, hooks)
            if (heldHandles.size || heldCommands.size || closeUnknown) { await never; throw new Error('Unknown metadata close') }
            return { operation: request.operation, outcome: result.branchDeleted ? 'completed' as const : 'partial' as const,
              cwd: request.args.cwd!, branch: request.args.branch, worktree: result.worktreeRemoved ? 'removed' as const : 'unchanged' as const,
              branchState: result.branchDeleted ? 'removed' as const : 'unchanged' as const, refreshRequired: true as const, closeReceipt: 'fs-and-child-stdio-closed' as const }
        })
        } catch (error) {
          if (error instanceof NativeWorktreeHookCloseUnknown) { quarantined = true; pending.add(never) }
          if (heldHandles.size || heldCommands.size || closeUnknown || quarantined) { await never; throw error }
          // This catch is reached only after the mutation callback actually entered,
          // and every held resource has a positive close. Preserve the original cause.
          facts = Object.freeze({ writeAttempted, worktreeRemoved: removed })
          candidate = Object.assign(new Error(error instanceof Error ? error.message : String(error), { cause: error }), facts)
          throw candidate
        }
      }).catch(error => {
        // Publish only after the outer mutation/lease wrapper actually settles.
        // A failure before callback entry or a different wrapper failure has no receipt.
        if (candidate && error === candidate && facts && !quarantined && !heldHandles.size && !heldCommands.size) {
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
