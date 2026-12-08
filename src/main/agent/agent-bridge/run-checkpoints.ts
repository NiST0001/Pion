import { randomUUID } from 'node:crypto'
import type { RpcClient } from '@earendil-works/pi-coding-agent'
import type { RunCheckpointStatus } from '../../../shared/types'
import { createGitRunCheckpoint, inspectGitRunCheckpoint, rollbackGitRunCheckpoint } from '../../checkpoints'
import type { RunStore } from '../../run-store'
import type { BackendRecord } from '../types'

type CheckpointBackend = Pick<BackendRecord, 'cwd' | 'checkpoint' | 'checkpointStatus' | 'checkpointRunId' | 'checkpointRefreshPromise'>

/** Create the run checkpoint on first write, at most once per run. The Bridge
 * uses the same promise on the original backend for its dispatch/stop gates. */
export function ensureRunCheckpoint(
  backend: CheckpointBackend & Pick<BackendRecord, 'activeRunId' | 'pendingRunIds' | 'checkpointCreatePromise'>,
  runStore: Pick<RunStore, 'update'>, publish: () => void, onSettled: () => void
): Promise<void> {
  const runId = backend.activeRunId ?? backend.pendingRunIds.at(-1)
  if (backend.checkpoint && backend.checkpointRunId === runId) return Promise.resolve()
  if (backend.checkpointCreatePromise) return backend.checkpointCreatePromise
  const promise = (async (): Promise<void> => {
    await prepareRunCheckpoint(backend, publish)
    backend.checkpointRunId = runId
    if (runId && backend.checkpoint) {
      const checkpoint = { ...backend.checkpoint, state: 'ready' as const }
      runStore.update(runId, (run) => {
        run.checkpoint = checkpoint
      })
    }
  })()
  backend.checkpointCreatePromise = promise
  const release = () => {
    if (backend.checkpointCreatePromise === promise) backend.checkpointCreatePromise = undefined
    onSettled()
  }
  void promise.then(release, release)
  return promise
}

async function prepareRunCheckpoint(backend: CheckpointBackend, publish: () => void): Promise<void> {
  if (backend.checkpointRefreshPromise) await backend.checkpointRefreshPromise.catch(() => null)
  backend.checkpointRunId = undefined
  try {
    const checkpoint = await createGitRunCheckpoint(backend.cwd)
    backend.checkpoint = checkpoint
    backend.checkpointStatus = {
      id: checkpoint.id,
      cwd: checkpoint.cwd,
      createdAt: checkpoint.createdAt,
      state: 'ready',
      hasChanges: false,
      changedFileCount: 0
    }
  } catch (error) {
    backend.checkpoint = undefined
    backend.checkpointStatus = {
      id: randomUUID(),
      cwd: backend.cwd,
      createdAt: Date.now(),
      state: 'unavailable',
      hasChanges: false,
      changedFileCount: 0,
      error: error instanceof Error ? error.message : String(error)
    }
  }
  publish()
}

export function refreshRunCheckpoint(backend: CheckpointBackend, publish: () => void, onSettled: () => void): Promise<RunCheckpointStatus | null> {
  if (backend.checkpointRefreshPromise) return backend.checkpointRefreshPromise
  const promise = (async (): Promise<RunCheckpointStatus | null> => {
    const checkpoint = backend.checkpoint
    const status = backend.checkpointStatus
    if (!checkpoint || !status || status.state !== 'ready') return status ?? null
    try {
      const inspection = await inspectGitRunCheckpoint(checkpoint)
      backend.checkpointStatus = { ...status, ...inspection, error: undefined }
    } catch (error) {
      backend.checkpointStatus = {
        ...status,
        state: 'unavailable',
        hasChanges: false,
        changedFileCount: 0,
        error: error instanceof Error ? error.message : String(error)
      }
    }
    publish()
    return backend.checkpointStatus
  })()
  backend.checkpointRefreshPromise = promise
  const release = () => {
    if (backend.checkpointRefreshPromise === promise) backend.checkpointRefreshPromise = undefined
    onSettled()
  }
  void promise.then(release, release)
  return promise
}

export async function rollbackRunCheckpoint(
  backend: (CheckpointBackend & { client: Pick<RpcClient, 'getState'> }) | null,
  runStore: Pick<RunStore, 'update'>, publish: () => void
): Promise<RunCheckpointStatus> {
  const checkpoint = backend?.checkpoint
  const status = backend?.checkpointStatus
  if (!backend || !checkpoint || !status) throw new Error('当前会话没有可恢复的运行检查点')
  if (status.state !== 'ready') {
    throw new Error(status.error || '当前运行检查点不可用')
  }
  const state = await backend.client.getState()
  if (state.isStreaming) throw new Error('Agent 运行期间不能恢复检查点，请先等待完成或中止运行')

  await rollbackGitRunCheckpoint(checkpoint)
  backend.checkpointStatus = {
    ...status,
    state: 'rolled-back',
    hasChanges: false,
    changedFileCount: 0,
    error: undefined
  }
  if (backend.checkpointRunId) {
    runStore.update(backend.checkpointRunId, (run) => {
      if (run.checkpoint) run.checkpoint.state = 'rolled-back'
    })
  }
  publish()
  return backend.checkpointStatus
}
