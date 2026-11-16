import { expect, it, vi } from 'vitest'
import { GitService } from '../../../../src/main/git-service'
import { VerificationService } from '../../../../src/main/verification'
import { WorkflowManager } from '../../../../src/main/workflow-manager'
import { IPC_EVENTS } from '../../../../src/shared/ipc'
import type { GitWorkspaceSnapshot, VerificationRun } from '../../../../src/shared/operations'
import type { WorkflowSnapshot } from '../../../../src/shared/workflows'

vi.mock('electron', () => { throw new Error('domain event services must not load Electron') })

it('retires the originating Git sink across an A→B→A rebind', async () => {
  const service = new GitService()
  let finish!: (value: GitWorkspaceSnapshot) => void
  const snapshot = { snapshotId: 'fixture' } as GitWorkspaceSnapshot
  const internals = service as unknown as {
    getStatusInternal(cwd: string): Promise<GitWorkspaceSnapshot>
    changedSnapshot(cwd: string): Promise<GitWorkspaceSnapshot>
  }
  const status = vi.spyOn(internals, 'getStatusInternal').mockImplementationOnce(() => new Promise((resolve) => { finish = resolve }))
  const a = { isAlive: () => true, send: vi.fn() }
  const b = { isAlive: () => true, send: vi.fn() }
  service.bind(a)
  const pending = internals.changedSnapshot('/fixture')
  service.bind(b)
  service.unbind(a)
  service.bind(a)
  finish(snapshot)
  await expect(pending).resolves.toBe(snapshot)
  expect(a.send).not.toHaveBeenCalled()
  expect(b.send).not.toHaveBeenCalled()
  status.mockResolvedValueOnce(snapshot)
  await internals.changedSnapshot('/fixture')
  expect(a.send).toHaveBeenCalledWith(IPC_EVENTS.GitSnapshot, { snapshot })
})

it('publishes verification and workflow updates only to the bound live host sink', async () => {
  const a = { isAlive: () => true, send: vi.fn() }
  const b = { isAlive: () => true, send: vi.fn() }
  const dead = { isAlive: () => false, send: vi.fn() }
  const verification = new VerificationService('/fixture/verification.json')
  const internal = verification as unknown as { changed(run: VerificationRun): void; scheduleWrite(): void }
  internal.scheduleWrite = vi.fn()
  verification.bind(a)
  verification.bind(b)
  verification.unbind(a)
  internal.changed({ id: 'run' } as VerificationRun)
  expect(a.send).not.toHaveBeenCalled()
  expect(b.send).toHaveBeenCalledWith(IPC_EVENTS.VerificationRuns, { runs: [{ id: 'run' }] })
  verification.bind(dead)
  internal.changed({ id: 'later' } as VerificationRun)
  expect(dead.send).not.toHaveBeenCalled()

  const workflows = new WorkflowManager({
    filePath: '/fixture/workflows.json', worktreeRoot: '/fixture/worktrees',
    permissionExtensionPath: async () => '/fixture/gate',
    workerRunner: { run: async () => ({ output: '' }), cancel: async () => undefined },
    verification: { run: async () => ({ state: 'not-found', summary: '' }), cancel: async () => undefined }
  })
  const workflowInternal = workflows as unknown as { changed(workflow: WorkflowSnapshot): Promise<void>; flush(): Promise<void> }
  workflowInternal.flush = vi.fn().mockResolvedValue(undefined)
  workflows.bind(a)
  workflows.bind(b)
  workflows.unbind(a)
  await workflowInternal.changed({ id: 'workflow', revision: 0 } as WorkflowSnapshot)
  expect(b.send).toHaveBeenCalledWith(IPC_EVENTS.WorkflowUpdated, {
    workflow: expect.objectContaining({ id: 'workflow', revision: 1 })
  })
  workflows.bind(dead)
  await workflowInternal.changed({ id: 'later', revision: 0 } as WorkflowSnapshot)
  expect(dead.send).not.toHaveBeenCalled()
})
