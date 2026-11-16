import { describe, expect, it, vi } from 'vitest'
import type { FileHandle } from 'node:fs/promises'
import { createNativeWorktreeHelperScope, NativeWorktreeHookCloseUnknown, takeNativeWorktreeClosedFailure } from '../../../../src/host/native/business/worktree-helper'
import { runGit, type NativeWorktreeHooks } from '../../../../src/main/git'
import type { NativeWorktreeLifecyclePort } from '../../../../src/host/native/business/worktrees'

vi.mock('node:fs/promises', () => ({
  lstat: vi.fn(async () => ({ dev: 1n, ino: 2n, isDirectory: () => true, isSymbolicLink: () => false })),
  realpath: vi.fn(async (path: string) => path)
}))
const sha = 'a'.repeat(40)
const registry = `worktree /fixture/project\0HEAD ${sha}\0branch refs/heads/main\0\0`
function harness() {
  const runner = { run: vi.fn(async (_id, spec, chunk) => {
    const args = spec.args
    if (args.includes('rev-parse')) chunk({ stream: 'stdout', text: args.includes('--verify') ? `${sha}\n` : '/fixture/project\n' })
    if (args.includes('list')) chunk({ stream: 'stdout', text: registry })
    return { exitCode: args.includes('config') ? 1 : 0, cancelled: false, timedOut: false, durationMs: 0,
      closeReceipt: { version: 1 as const, boundary: 'child-and-stdio-closed' as const } }
  }) }
  const scope = createNativeWorktreeHelperScope({ runner, assertCurrent() {}, assertMutationReady: vi.fn(),
    withMutation: async (_cwd, operation) => operation() })
  const request: Parameters<NativeWorktreeLifecyclePort['run']>[0] = {
    operation: 'createWorktree', args: { root: '/fixture/project', branch: 'new', cwd: null,
      snapshotId: 'snapshot', stamp: 'stamp', revision: 'revision', confirmed: true, sideEffectsConfirmed: true }, ownerId: 1,
    mainRoot: '/fixture/project', expectedHead: sha,
    registry: [{ cwd: '/fixture/project', name: 'main', gitBranch: 'main', isMain: true }],
    beforeFirstWrite: vi.fn(async () => {}), assertCurrent() {}
  }
  return { runner, scope, request }
}

describe('native original worktree helper scope (source regression)', () => {
  it('pins original add to captured HEAD and returns positive actual close', async () => {
    const { scope, request, runner } = harness()
    const createBranch = vi.fn(async (_cwd: string, _name: string, hooks?: NativeWorktreeHooks) => {
      await hooks!.beforeFirstWrite(); await hooks!.beforeEachWrite()
      await runGit(request.args.root, ['worktree', 'add', '-b', 'new', '/fixture/project/.pion-worktrees/new', sha])
      return { cwd: '/fixture/project/.pion-worktrees/new', name: 'new', gitBranch: 'new', isMain: false }
    })
    const result = await scope.run(request, { createBranch, deleteBranch: vi.fn() }, async () => {})
    expect(result.closeReceipt).toBe('fs-and-child-stdio-closed')
    expect(result.worktree).toBe('created')
    expect(request.beforeFirstWrite).toHaveBeenCalledTimes(1)
    expect(runner.run.mock.calls.some(([, spec]) => spec.args.at(-1) === sha && spec.args.includes('add'))).toBe(true)
    expect(scope.actualPending).toBe(false)
  })
  it('disables literal pathspecs only for the fixed check-ignore pathname', async () => {
    const { scope, request, runner } = harness()
    const checkIgnore = ['check-ignore', '--quiet', '--no-index', '--', '.pion-worktrees/']
    await scope.run(request, {
      createBranch: vi.fn(async () => {
        await runGit(request.args.root, checkIgnore)
        await expect(runGit(request.args.root, [...checkIgnore.slice(0, -1), 'other/'])).rejects.toThrow('argv')
        await expect(runGit(request.args.root, ['check-ignore', '--quiet', '--', '.pion-worktrees/'])).rejects.toThrow('argv')
        await runGit(request.args.root, ['worktree', 'add', '-b', 'new', '/fixture/project/.pion-worktrees/new', sha])
        return { cwd: '/fixture/project/.pion-worktrees/new', name: 'new', gitBranch: 'new', isMain: false }
      }), deleteBranch: vi.fn()
    }, async () => {})
    const config = ['--no-lazy-fetch', '--no-pager', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', '-c', 'core.hooksPath=/dev/null']
    const checks = runner.run.mock.calls.filter(([, spec]) => spec.args.includes('check-ignore'))
    expect(checks).toHaveLength(1)
    expect(checks[0][1].args).toEqual([...config, ...checkIgnore])
    for (const [, spec] of runner.run.mock.calls) {
      expect(spec.inheritEnv).toBe(false)
      expect(spec.env).toMatchObject({
        GIT_LITERAL_PATHSPECS: spec.args.includes('check-ignore') ? '0' : '1',
        GIT_NO_LAZY_FETCH: '1', GIT_NO_REPLACE_OBJECTS: '1', GIT_OPTIONAL_LOCKS: '0',
        GIT_TERMINAL_PROMPT: '0', GIT_CONFIG_NOSYSTEM: '1',
        GIT_CONFIG_GLOBAL: process.platform === 'win32' ? 'NUL' : '/dev/null'
      })
      expect(spec.args.slice(0, config.length)).toEqual(config)
    }
    expect(runner.run.mock.calls.some(([, spec]) => spec.args.includes('config'))).toBe(true)
    expect(scope.actualPending).toBe(false)
  })
  it('rejects fetch and an unpinned add before spawning them', async () => {
    const { scope, request, runner } = harness()
    const createBranch = vi.fn(async () => {
      await expect(runGit(request.args.root, ['fetch', 'origin'])).rejects.toThrow('argv')
      await expect(runGit(request.args.root, ['worktree', 'add', '-b', 'new', '/fixture/project/.pion-worktrees/new', 'HEAD'])).rejects.toThrow('argv')
      throw new Error('stopped before writes')
    })
    await expect(scope.run(request, { createBranch, deleteBranch: vi.fn() }, async () => {})).rejects.toThrow('stopped before writes')
    expect(runner.run.mock.calls.some(([, spec]) => spec.args.includes('fetch') || spec.args.includes('add'))).toBe(false)
  })
  it('brands only actually entered, positively closed failures and preserves message/cause', async () => {
    const { scope, request, runner } = harness()
    const original = new Error('normal preflight rejection')
    const failure = await scope.run(request, { createBranch: vi.fn(async () => { throw original }), deleteBranch: vi.fn() }, async () => {}).catch(error => error)
    expect(failure).toMatchObject({ message: original.message, cause: original, writeAttempted: false, worktreeRemoved: false })
    expect(takeNativeWorktreeClosedFailure({ ...failure }, request)).toBeUndefined()
    expect(takeNativeWorktreeClosedFailure(Object.assign(new Error(original.message), failure), request)).toBeUndefined()
    expect(takeNativeWorktreeClosedFailure(failure, { ...request, args: { ...request.args } })).toBeUndefined()
    expect(takeNativeWorktreeClosedFailure(failure, request)).toEqual({ writeAttempted: false, worktreeRemoved: false })
    expect(takeNativeWorktreeClosedFailure(failure, request)).toBeUndefined()
    expect(runner.run).toHaveBeenCalled()
    expect(scope.actualPending).toBe(false)
    await scope.shutdown()
  })
  it('does not brand a mutation lease failure before callback entry', async () => {
    const { request, runner } = harness()
    const error = new Error('lease close unknown')
    const scope = createNativeWorktreeHelperScope({ runner, assertCurrent() {}, assertMutationReady() {},
      withMutation: async () => { throw error } })
    const failure = await scope.run(request, { createBranch: vi.fn(), deleteBranch: vi.fn() }, async () => {}).catch(value => value)
    expect(failure).toBe(error)
    expect(takeNativeWorktreeClosedFailure(failure, request)).toBeUndefined()
    expect(runner.run).not.toHaveBeenCalled()
  })
  it('keeps the original mutation lease when a synchronous native hook reports sticky root close unknown', async () => {
    const { request, runner } = harness()
    let held = false
    const scope = createNativeWorktreeHelperScope({ runner, assertCurrent() {}, assertMutationReady() {},
      withMutation: async (_cwd, work) => { held = true; try { return await work() } finally { held = false } } })
    const signal = new NativeWorktreeHookCloseUnknown('root close unknown')
    request.assertCurrent = () => { throw signal }
    let settled = false
    void scope.run(request, { createBranch: vi.fn(), deleteBranch: vi.fn() }, async () => {}).then(() => { settled = true }, () => { settled = true })
    await vi.waitFor(() => expect(() => scope.assertReady(request.args.root)).toThrow('close unknown'))
    expect(held).toBe(true)
    expect(settled).toBe(false)
    expect(scope.actualPending).toBe(true)
    expect(takeNativeWorktreeClosedFailure(signal, request)).toBeUndefined()
  })
  it('retains the original command when its child/stdio receipt is absent', async () => {
    const { request, runner, scope } = harness()
    runner.run.mockResolvedValueOnce({ exitCode: 1, cancelled: false, timedOut: false, durationMs: 0 } as never)
    let settled = false
    void scope.run(request, { createBranch: vi.fn(), deleteBranch: vi.fn() }, async () => {}).then(() => { settled = true }, () => { settled = true })
    await vi.waitFor(() => expect(() => scope.assertReady(request.args.root)).toThrow('close unknown'))
    expect(scope.actualPending).toBe(true)
    expect(settled).toBe(false)
  })
  it('retains the original FD and actual pending when close fails', async () => {
    const { scope, request } = harness()
    const fd = {} as FileHandle
    let reached!: () => void
    const observed = new Promise<void>(resolve => { reached = resolve })
    let finished = false
    const operation = scope.run(request, {
      createBranch: vi.fn(async (cwd, name, hooks) => {
        hooks!.opened(fd)
        try { hooks!.unknownClose(fd, new Error('close failed')) } finally { reached() }
        return { cwd: `${cwd}/.pion-worktrees/${name}`, name, gitBranch: name, isMain: false }
      }), deleteBranch: vi.fn()
    }, async () => {})
    void operation.then(() => { finished = true }, () => { finished = true })
    await observed
    await Promise.resolve()
    expect(scope.actualPending).toBe(true)
    expect(finished).toBe(false)
    expect(() => scope.assertReady(request.args.root)).toThrow('close unknown')
  })
})
