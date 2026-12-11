import { describe, expect, it, vi } from 'vitest'
import { deleteWorktreeBranch } from '../../../../src/main/git/branch-delete'
import { runGit, withScopedWorktreeRunner } from '../../../../src/main/git'
import { createNativeWorktreeHelperScope } from '../../../../src/host/native/business/worktree-helper'
import type { NativeWorktreeLifecyclePort } from '../../../../src/host/native/business/worktrees'

const root = '/fixture/project'
const target = '/fixture/project/.pion-worktrees/topic'
const sha = 'a'.repeat(40)
const request = (operation: 'renameBranch' | 'createWorktree'): Parameters<NativeWorktreeLifecyclePort['run']>[0] => ({
  operation, args: { root, cwd: operation === 'renameBranch' ? root : null, branch: 'topic', newBranch: 'renamed',
    snapshotId: 'snapshot', stamp: 'stamp', revision: 'revision', confirmed: true, sideEffectsConfirmed: true },
  ownerId: 1, mainRoot: root, expectedHead: sha,
  registry: [{ cwd: root, name: 'topic', gitBranch: 'topic', isMain: true }],
  beforeFirstWrite: async () => {}, assertCurrent() {}
})

describe('final Git simplification (mock commands only)', () => {
  it('delegates deletion eligibility to non-force Git, without clean/ancestor/registry preflight', async () => {
    const calls: string[][] = []
    const result = await withScopedWorktreeRunner(async (cwd, args) => {
      expect(cwd).toBe(root)
      calls.push(args)
      return Buffer.from('')
    }, () => deleteWorktreeBranch(root, target, 'topic', () => {}))
    expect(result).toEqual({ worktreeRemoved: true, branchDeleted: true })
    expect(calls).toEqual([['worktree', 'remove', '--', target], ['branch', '-d', '--', 'topic']])
  })
  it('keeps partial removal when Git branch -d refuses an unmerged ref', async () => {
    const calls: string[][] = []
    const result = await withScopedWorktreeRunner(async (_cwd, args) => {
      calls.push(args)
      if (args[0] === 'branch') throw new Error('not fully merged')
      return Buffer.from('')
    }, () => deleteWorktreeBranch(root, target, 'topic', () => {}))
    expect(result).toMatchObject({ worktreeRemoved: true, branchDeleted: false })
    expect(calls.every(args => !args.includes('--force') && !args.includes('-D'))).toBe(true)
  })
  it('leaves Git remove refusal local and permits a later explicit attempt', async () => {
    let attempts = 0
    await withScopedWorktreeRunner(async () => {
      if (++attempts === 1) throw new Error('working tree contains modifications')
      return Buffer.from('')
    }, async () => {
      await expect(deleteWorktreeBranch(root, target, 'topic', () => {})).rejects.toThrow('modifications')
      await expect(deleteWorktreeBranch(root, target, 'topic', () => {})).resolves.toMatchObject({ branchDeleted: true })
    })
    expect(attempts).toBe(3)
  })
  it('renames with branch -m and skips unrelated clean, progress and unique-registry checks', async () => {
    const runner = { run: vi.fn(async (_id, spec) => {
      if (!spec.args.includes('branch')) throw new Error('display read retired')
      expect(spec.args.slice(-4)).toEqual(['branch', '-m', 'topic', 'renamed'])
      return { exitCode: 0, cancelled: false, timedOut: false, durationMs: 0,
        closeReceipt: { version: 1 as const, boundary: 'child-and-stdio-closed' as const } }
    }) }
    const scope = createNativeWorktreeHelperScope({ runner, assertCurrent() {}, assertMutationReady() {},
      withMutation: async (_cwd, work) => work() })
    // The post-rename list is display-only; its retired read may fail without
    // changing the already completed ref move into an operation failure.
    const result = await scope.run(request('renameBranch'), { createBranch: vi.fn(), deleteBranch: vi.fn() }, () => {})
    expect(result).toMatchObject({ branchState: 'renamed', outcome: 'completed' })
    expect(scope.actualPending).toBe(false)
  })
  it('keeps a successful create when the original helper loses its publication owner', async () => {
    let live = true
    const runner = { run: vi.fn(async (_id, spec, emit) => {
      if (spec.args.includes('rev-parse')) emit({ stream: 'stdout', text: `${sha}\n` })
      if (spec.args.includes('add')) live = false
      return { exitCode: spec.args.includes('config') ? 1 : 0, cancelled: false, timedOut: false, durationMs: 0,
        closeReceipt: { version: 1 as const, boundary: 'child-and-stdio-closed' as const } }
    }) }
    const scope = createNativeWorktreeHelperScope({ runner, assertCurrent() { if (!live) throw new Error('retired') },
      assertMutationReady() {}, withMutation: async (_cwd, work) => work() })
    const result = await scope.run(request('createWorktree'), {
      createBranch: vi.fn(async () => {
        await runGit(root, ['worktree', 'add', '-b', 'topic', target, sha])
        throw new Error('publication retired')
      }), deleteBranch: vi.fn()
    }, () => {})
    expect(result).toMatchObject({ cwd: target, worktree: 'created', branchState: 'created' })
    expect(scope.actualPending).toBe(false)
  })
})
