import { expect, it, vi } from 'vitest'
import { ensureRunCheckpoint } from '../../../src/main/agent/agent-bridge/run-checkpoints'
import type { BackendRecord } from '../../../src/main/agent/types'
import type { GitRunCheckpoint } from '../../../src/main/checkpoints'

const git = vi.hoisted(() => ({ createGitRunCheckpoint: vi.fn<(cwd: string) => Promise<GitRunCheckpoint>>() }))
vi.mock('../../../src/main/checkpoints', () => ({
  ...git, inspectGitRunCheckpoint: vi.fn(), rollbackGitRunCheckpoint: vi.fn()
}))

it('holds the original backend checkpoint promise until Git actually settles', async () => {
  let finish!: (checkpoint: GitRunCheckpoint) => void
  git.createGitRunCheckpoint.mockImplementation(() => new Promise(resolve => { finish = resolve }))
  const backend: Pick<BackendRecord, 'cwd' | 'activeRunId' | 'pendingRunIds' | 'checkpoint' | 'checkpointStatus'
    | 'checkpointRunId' | 'checkpointCreatePromise' | 'checkpointRefreshPromise'> = {
    cwd: '/fixture', activeRunId: 'original', pendingRunIds: []
  }
  const update = vi.fn(() => null)
  const publish = vi.fn()
  const settled = vi.fn()
  const ensure = () => ensureRunCheckpoint(backend, { update }, publish, settled)
  const creation = ensure()
  expect(ensure()).toBe(creation)
  expect(backend.checkpointCreatePromise).toBe(creation)
  expect(git.createGitRunCheckpoint).toHaveBeenCalledExactlyOnceWith(backend.cwd)
  expect(publish).not.toHaveBeenCalled()
  expect(settled).not.toHaveBeenCalled()

  backend.activeRunId = 'later'
  const checkpoint = { id: 'checkpoint', cwd: backend.cwd, createdAt: 10, worktreeTree: 'worktree', indexTree: 'index' }
  finish(checkpoint)
  await creation
  expect(backend.checkpoint).toBe(checkpoint)
  expect(backend.checkpointRunId).toBe('original')
  expect(update).toHaveBeenCalledExactlyOnceWith('original', expect.any(Function))
  expect(publish).toHaveBeenCalledOnce()
  expect(backend.checkpointCreatePromise).toBeUndefined()
  expect(settled).toHaveBeenCalledOnce()
})
