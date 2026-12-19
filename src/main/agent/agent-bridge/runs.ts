import { resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { ImageContent, RunCheckpointStatus } from '../../../shared/types'
import { rollbackGitRunCheckpoint } from '../../checkpoints'
import type { RunOperation, RunOperationState, RunRecoveryCandidate, RunTelemetryQuery } from '../../../shared/operations'
import { EMPTY_TOKEN_USAGE } from '../../run-store'
import { hasRunDispatchEvidence } from './queue'
import type { BackendRecord } from '../types'
import { promptPreview } from '../utils'
import { trackRunEvent } from './run-events'
import type { BridgeRuntime } from './runtime'

type RunsPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'applyDesiredMode' | 'assertDispatchLease'
  | 'assertHistoryAvailable' | 'backendPool' | 'backendStillOwned' | 'createRun' | 'dispatchPrompt'
  | 'ensureActiveBackend' | 'getActiveBackend' | 'interruptOwnedTurn' | 'interruptQueuedDispatch'
  | 'prepareToolReceipt' | 'pushQueueSnapshot' | 'pushRunCheckpoint' | 'pushRunningSessionPaths'
  | 'recoverPromptFailure' | 'refreshRunCheckpoint' | 'reserveDispatch' | 'resetRunCheckpoint'
  | 'runCompletedListeners' | 'runStore' | 'start' | 'switchSession' | 'syncBackendSession'
>

/** Reset checkpoint state at dispatch; the real checkpoint is created lazily
    when the first write-capable tool call fires (gated by the extension). */
export function resetRunCheckpoint(bridge: RunsPort, backend: BackendRecord): void {
  backend.checkpoint = undefined
  backend.checkpointStatus = undefined
  backend.checkpointRunId = undefined
  if (bridge.activeKey === backend.key) bridge.pushRunCheckpoint()
}

export async function getRunCheckpoint(bridge: RunsPort): Promise<RunCheckpointStatus | null> {
  const backend = bridge.getActiveBackend()
  if (!backend) return null
  const state = await backend.client.getState().catch(() => null)
  if (backend.checkpoint && !state?.isStreaming) return bridge.refreshRunCheckpoint(backend)
  return backend.checkpointStatus ?? null
}

export function createRun(
  bridge: RunsPort,
  backend: BackendRecord,
  state: {
    sessionId?: string
    model?: { provider?: string; id?: string; contextWindow?: number }
  } | null,
  message: string,
  images: ImageContent[],
  kind: RunOperation['kind'],
  initialState: Extract<RunOperationState, 'queued' | 'dispatching'>
): RunOperation {
  const run = bridge.runStore.create({
    id: randomUUID(),
    cwd: resolve(backend.cwd),
    sessionPath: backend.sessionPath ? resolve(backend.sessionPath) : undefined,
    sessionId: state?.sessionId,
    usageBackendId: backend.usageBackendId ??= randomUUID(),
    kind,
    state: initialState,
    createdAt: Date.now(),
    provider: state?.model?.provider,
    modelId: state?.model?.id,
    contextWindow: state?.model?.contextWindow,
    prompt: { message, images },
    promptPreview: promptPreview(message),
    // Checkpoints are created lazily at the first write-capable tool call
    // and bound to the run by ensureRunCheckpoint.
    checkpoint: undefined,
    usage: { ...EMPTY_TOKEN_USAGE },
    tools: [],
    compactions: [],
    revision: 0
  })
  if (initialState === 'dispatching') {
    // RpcClient.prompt resolves on acceptance, which may precede
    // agent_start. Reserve the backend during that dispatch gap so
    // a second Enter cannot start a concurrent prompt.
    backend.busy = true
  }
  if (initialState === 'queued') backend.pendingRunIds.push(run.id)
  else backend.activeRunId = run.id
  return run
}

/** Reset stale checkpoint state when a queued run is dispatched; the real
    checkpoint is created lazily at the first write-capable tool call. */
export function prepareQueuedRunForDispatch(bridge: RunsPort, backend: BackendRecord, runId: string): void {
  const queued = bridge.runStore.get(runId)
  if (!queued || queued.state !== 'queued' || hasRunDispatchEvidence(queued)) {
    throw new Error('该消息已开始派发，不能作为未发送消息重发')
  }
  bridge.resetRunCheckpoint(backend)
  bridge.runStore.update(runId, (run) => {
    run.state = 'dispatching'
    run.usageBackendId = backend.usageBackendId ??= randomUUID()
    run.dispatchedAt = undefined
    run.agentStartedAt = undefined
    run.agentEndedAt = undefined
    run.settledAt = undefined
    run.interruptedAt = undefined
    run.stopReason = undefined
    run.error = undefined
    run.checkpoint = undefined
  })
}

export function updateRunSession(bridge: RunsPort, backend: BackendRecord, sessionPath: string, sessionId?: string): void {
  const ids = new Set([
    backend.activeRunId,
    ...backend.pendingRunIds,
    ...(backend.companionRunIds ?? []),
    ...(backend.localFollowUps ?? []).map(item => item.runId)
  ])
  const path = resolve(sessionPath)
  for (const id of ids) if (id) bridge.runStore.bindSession(id, path, sessionId)
}

export function trackBackendEvent(bridge: RunsPort, backend: BackendRecord, event: unknown, type: string | undefined): void {
  if (!type) return
  const completed = trackRunEvent({
    store: bridge.runStore,
    current: () => bridge.backendPool.get(backend.key) === backend,
    prepareReceipt: id => bridge.prepareToolReceipt(backend, id),
    interrupt: runId => bridge.interruptOwnedTurn(backend, runId)
  }, backend, event, type)
  if (!completed) return
  const refreshPromise = bridge.refreshRunCheckpoint(backend)
  const previousCompletion = backend.runCompletionPromise
  const ownCompletion = refreshPromise.then(
    () => undefined,
    (error) => {
      console.error('[oneiron] run checkpoint refresh failed:', error)
    }
  ).then(async () => {
    for (const listener of bridge.runCompletedListeners) {
      try {
        await listener(completed)
      } catch (error) {
        console.error('[oneiron] run completion listener failed:', error)
      }
    }
  })
  const completionPromise = previousCompletion
    ? Promise.allSettled([previousCompletion, ownCompletion]).then(() => undefined)
    : ownCompletion
  backend.runCompletionPromise = completionPromise
  bridge.pushRunningSessionPaths()
}

/** Legacy queued records may already carry a dispatch attempt for this run. */
export function interruptQueuedDispatch(bridge: RunsPort, run: RunOperation): RunOperation {
  if (run.state !== 'queued' || !hasRunDispatchEvidence(run)) return run
  return bridge.runStore.update(run.id, current => {
    if (current.state !== 'queued') return
    current.state = 'interrupted'
    current.interruptedAt ??= Date.now()
  }) ?? run
}

export async function getRunRecoveryCandidates(bridge: RunsPort, query: RunTelemetryQuery = {}): Promise<RunRecoveryCandidate[]> {
  const runs = bridge.runStore.list(query)
  const candidates: RunRecoveryCandidate[] = []
  for (const record of runs) {
    const run = bridge.interruptQueuedDispatch(record)
    if (run.state !== 'interrupted' && run.state !== 'failed' && run.state !== 'aborted') continue
    candidates.push({
      run,
      reason: 'interrupted-run',
      canResume: true,
      canRestoreCheckpoint: run.checkpoint?.state === 'ready',
      note: '上一轮可能已执行部分工具。续接会先要求 Agent 检查当前工作区，且不会重放旧工具调用。'
    })
  }
  return candidates
}

export async function discardRunRecovery(bridge: RunsPort, runId: string): Promise<RunOperation> {
  const run = bridge.runStore.get(runId)
  if (!run || (run.state !== 'interrupted' && !(run.state === 'queued' && run.interruptedAt !== undefined))) {
    throw new Error('这条运行记录已不再等待恢复')
  }
  const updated = bridge.runStore.update(runId, (current) => {
    current.state = 'discarded'
    current.settledAt ??= Date.now()
    current.stopReason = 'recovery-discarded'
  })
  if (!updated) throw new Error('运行记录不存在')
  for (const backend of bridge.backendPool.values()) {
    backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== runId)
    backend.localFollowUps = backend.localFollowUps?.filter((item) => item.runId !== runId)
    backend.companionRunIds = backend.companionRunIds?.filter((id) => id !== runId)
    if (backend.activeRunId === runId) backend.activeRunId = undefined
    bridge.pushQueueSnapshot(backend)
  }
  return updated
}

export async function resumeRun(bridge: RunsPort, runId: string): Promise<RunOperation> {
  let source = bridge.runStore.get(runId)
  if (!source || (source.state !== 'interrupted' && !(source.state === 'queued' && source.interruptedAt !== undefined)
    && source.state !== 'failed' && source.state !== 'aborted')) {
    throw new Error('这条运行记录已不再等待恢复')
  }
  source = bridge.interruptQueuedDispatch(source)

  if (source.sessionPath) {
    const target = resolve(source.sessionPath)
    if (bridge.activeSessionPath !== target) {
      const result = await bridge.switchSession(target)
      if (result.cancelled) throw new Error('无法切换到待恢复的会话')
    }
  } else if (resolve(bridge.activeCwd ?? '') !== resolve(source.cwd)) {
    await bridge.start(source.cwd)
  }

  const backend = await bridge.ensureActiveBackend()
  if (resolve(backend.cwd) !== resolve(source.cwd)) throw new Error('待恢复运行不属于当前工作区')
  const lease = bridge.reserveDispatch(backend)
  const state = await backend.client.getState()
  bridge.assertDispatchLease(lease)
  bridge.assertHistoryAvailable()
  if (state.isStreaming || state.isCompacting || backend.busy || backend.compacting) {
    throw new Error('当前会话仍在运行，请完成或中止后再恢复')
  }

  backend.busy = true
  let run: RunOperation | undefined
  try {
    bridge.resetRunCheckpoint(backend)
    await bridge.applyDesiredMode(backend, lease)
    bridge.assertDispatchLease(lease)
    const interrupted = source.state !== 'queued'
    const message = interrupted
      ? [
          '请安全地续接一轮被中断的任务。',
          `原始任务：${source.prompt.message || '（仅包含图像附件）'}`,
          '上一轮可能已经修改文件或执行工具。请先检查会话记录、git status 和当前文件，不要重复不可逆或外部副作用操作；然后从尚未完成的部分继续，并在结束前验证结果。'
        ].join('\n\n')
      : source.prompt.message
    run = bridge.createRun(
      backend,
      state,
      message,
      source.prompt.images,
      'recovery',
      'dispatching'
    )
    bridge.runStore.update(run.id, (current) => {
      current.recoveredFromRunId = source.id
    })
    const client = backend.client
    await bridge.dispatchPrompt(backend, run.id, message, source.prompt.images, lease)
    const accepted = bridge.runStore.get(run.id)
    if (!bridge.backendStillOwned(backend) || backend.client !== client || !accepted
      || accepted.state === 'discarded' || accepted.state === 'failed' || accepted.state === 'aborted'
      || accepted.state === 'interrupted') throw new Error('续接未被当前 Agent 接受')
    bridge.runStore.update(source.id, (current) => {
      current.state = 'discarded'
      current.settledAt ??= Date.now()
      current.stopReason = 'resumed-as-new-run'
    })
    await bridge.syncBackendSession(backend)
    return bridge.runStore.get(run.id) ?? run
  } catch (error) {
    bridge.recoverPromptFailure(backend, lease, run, error)
    throw error
  }
}

export async function restoreRecoveredCheckpoint(bridge: RunsPort, runId: string): Promise<RunCheckpointStatus> {
  const run = bridge.runStore.get(runId)
  const checkpoint = run?.checkpoint
  if (!run || !checkpoint || checkpoint.state !== 'ready') {
    throw new Error('这条运行没有可恢复的持久化检查点')
  }
  const busy = [...bridge.backendPool.values()].some((backend) => (
    resolve(backend.cwd) === resolve(checkpoint.cwd) && backend.busy
  ))
  if (busy) throw new Error('项目中仍有 Agent 正在运行，请先等待完成或中止运行')
  try {
    await rollbackGitRunCheckpoint(checkpoint)
    bridge.runStore.update(runId, (current) => {
      if (current.checkpoint) current.checkpoint.state = 'rolled-back'
    })
    return {
      id: checkpoint.id,
      cwd: checkpoint.cwd,
      createdAt: checkpoint.createdAt,
      state: 'rolled-back',
      hasChanges: false,
      changedFileCount: 0
    }
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    bridge.runStore.update(runId, (current) => {
      if (current.checkpoint) {
        current.checkpoint.state = 'unavailable'
        current.checkpoint.error = message
      }
    })
    throw error
  }
}
