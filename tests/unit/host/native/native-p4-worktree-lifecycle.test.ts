import { describe, expect, it, vi } from 'vitest'
import { parseNativeP4GitArgs } from '../../../../src/shared/desktop-protocol/native-p4-git'
import { invokeNativeWorktreeLifecycle, type NativeWorktreeLifecyclePort } from '../../../../src/host/native/business/worktrees'

const snapshot = { root: '/project', stamp: 'root-devino', revision: 'revision', snapshotId: 'snapshot', confirmed: true, sideEffectsConfirmed: true }
describe('native worktree/discard intent and original lifecycle adapter', () => {
  it('requires explicit per-file discard and exact typed worktree intent', () => {
    expect(parseNativeP4GitArgs('discard', { ...snapshot, paths: ['a'], message: null })).toMatchObject({ paths: ['a'] })
    for (const paths of [[], ['a', 'b'], ['../a'], ['dir//a']]) {
      expect(() => parseNativeP4GitArgs('discard', { ...snapshot, paths, message: null })).toThrow()
    }
    expect(() => parseNativeP4GitArgs('createWorktree', { ...snapshot, branch: 'topic', cwd: '/guessed' })).toThrow()
    expect(() => parseNativeP4GitArgs('deleteWorktree', { ...snapshot, branch: 'topic', cwd: '/project/.pion-worktrees/topic' })).not.toThrow()
  })
  it('preserves removed-worktree/retained-branch partial state and explicit disabled PTY', async () => {
    const assertCurrent = vi.fn()
    const receipt = { operation: 'deleteWorktree' as const, outcome: 'partial' as const,
      cwd: '/project/.pion-worktrees/topic', branch: 'topic', worktree: 'removed' as const,
      branchState: 'unchanged' as const, refreshRequired: true as const, closeReceipt: 'fs-and-child-stdio-closed' as const }
    const port: NativeWorktreeLifecyclePort = { terminal: { kind: 'disabled' }, assertReady: vi.fn(), run: vi.fn(async request => {
      await request.beforeFirstWrite(); request.assertCurrent(); return receipt
    }) }
    const result = await invokeNativeWorktreeLifecycle(port, { operation: 'deleteWorktree',
      args: { ...snapshot, confirmed: true, sideEffectsConfirmed: true, branch: 'topic', cwd: receipt.cwd }, ownerId: 7,
      mainRoot: '/project', expectedHead: 'a'.repeat(40), registry: [], beforeFirstWrite: vi.fn(async () => {}), assertCurrent })
    expect(result).toEqual({ operation: 'deleteWorktree', outcome: 'partial', cwd: receipt.cwd, branch: 'topic',
      worktree: 'removed', branchState: 'unchanged', refreshRequired: true })
    expect(assertCurrent).toHaveBeenCalled()
  })
  it('awaits the real enabled-terminal gate and rejects missing physical close receipts', async () => {
    const run = vi.fn(async () => ({ operation: 'createWorktree', outcome: 'unknown', cwd: null, branch: 'topic',
      worktree: 'unknown', branchState: 'unknown', refreshRequired: true }))
    const assertIdle = vi.fn(async () => { throw new Error('actual terminal pending') })
    const request = { operation: 'createWorktree' as const, args: { ...snapshot, confirmed: true as const, sideEffectsConfirmed: true as const,
      branch: 'topic', cwd: null }, ownerId: 7, mainRoot: '/project', expectedHead: 'a'.repeat(40), registry: [],
      beforeFirstWrite: vi.fn(async () => {}), assertCurrent: vi.fn() }
    const port = { terminal: { kind: 'enabled', assertIdle }, assertReady: vi.fn(), run } as unknown as NativeWorktreeLifecyclePort
    await expect(invokeNativeWorktreeLifecycle(port, request)).rejects.toThrow('actual terminal pending')
    expect(run).not.toHaveBeenCalled()
    port.terminal = { kind: 'disabled' }
    await expect(invokeNativeWorktreeLifecycle(port, request)).rejects.toThrow('close unknown')
  })
})
