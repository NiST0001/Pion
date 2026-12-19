import type { NativeSendAccepted } from '../../../shared/desktop-protocol/native-conversation'
import { capabilityNeedsApplication } from '../capability-state'
import type { ImageContent } from '../../../shared/types'
import type { RunOperation } from '../../../shared/operations'
import type { BackendRecord, PendingBackendScope } from '../types'
import type { BridgeRuntime } from './runtime'

type DispatchPort = Pick<BridgeRuntime,
  | 'assertDispatchLease' | 'backendPool' | 'backendQueue' | 'backendStillOwned' | 'dispatchLifecycle'
  | 'dispatchLifecycles' | 'dispatchNextLocalFollowUp' | 'interruptOwnedTurn' | 'pushQueueSnapshot'
  | 'pushRunningSessionPaths' | 'reserveDispatch' | 'runStore' | 'scheduleCapabilityApplications'
  | 'stopping'
>

export function dispatchLifecycle(bridge: DispatchPort, backend: BackendRecord): { generation: number; token?: symbol } {
  bridge.dispatchLifecycles ??= new WeakMap()
  let lifecycle = bridge.dispatchLifecycles.get(backend)
  if (!lifecycle) {
    lifecycle = { generation: 0 }
    bridge.dispatchLifecycles.set(backend, lifecycle)
  }
  return lifecycle
}

export function backendStillOwned(bridge: DispatchPort, backend: BackendRecord): boolean {
  return !bridge.stopping && !backend.historyMutation && !backend.historyStopFailed
    && bridge.backendPool.get(backend.key) === backend
}

export function capturePendingScope(bridge: DispatchPort, backend: BackendRecord): PendingBackendScope {
  const lifecycle = bridge.dispatchLifecycle(backend)
  return { backend, client: backend.client, runId: backend.activeRunId,
    token: lifecycle.token, generation: lifecycle.generation }
}

export function pendingScopeOwned(bridge: DispatchPort, scope: PendingBackendScope | undefined, backend: BackendRecord): boolean {
  if (!scope) return false
  const lifecycle = bridge.dispatchLifecycle(backend)
  return scope.backend === backend && bridge.backendStillOwned(backend)
    && backend.client === scope.client && backend.activeRunId === scope.runId
    && lifecycle.token === scope.token && lifecycle.generation === scope.generation
}

/** Preserve failed-turn classification without imposing a lasting queue policy. */
export function interruptOwnedTurn(bridge: DispatchPort, backend: BackendRecord, runId: string | null | undefined = backend.activeRunId): void {
  if (!bridge.backendStillOwned(backend) || !backend.activeRunId
    || (runId && backend.activeRunId !== runId)) return
  backend.turnInterrupted = true
  backend.queueAutoReady = false
}

export function reserveDispatch(bridge: DispatchPort, backend: BackendRecord): { owns: () => boolean; ownsReservation: () => boolean } {
  const lifecycle = bridge.dispatchLifecycle(backend)
  const generation = lifecycle.generation
  const client = backend.client
  // Queuing/steering while a prompt is reserved must not steal that prompt's
  // event-free recovery lease. Competing idle state reads still invalidate it.
  const token = backend.busy && lifecycle.token ? lifecycle.token : Symbol('dispatch lease')
  lifecycle.token = token
  const ownsReservation = (): boolean => bridge.backendStillOwned(backend)
    && backend.client === client && lifecycle.token === token
  return { ownsReservation, owns: () => ownsReservation() && lifecycle.generation === generation }
}

export function recoverPromptFailure(
  bridge: DispatchPort,
  backend: BackendRecord, lease: { owns: () => boolean }, run: RunOperation | null | undefined, error: unknown
): void {
  if (!lease.owns() || (run && (backend.activeRunId !== run.id
    || bridge.runStore.get(run.id)?.state !== 'dispatching'))) return
  bridge.interruptOwnedTurn(backend, run?.id)
  backend.queueAutoReady = false
  const attempted = run && bridge.runStore.get(run.id)?.dispatchedAt !== undefined
  // An RPC rejection is not proof that the child stopped or never accepted
  // the input. Keep its reservation until the real lifecycle closes it.
  if (!attempted) {
    backend.activeRunId = undefined
    backend.busy = false
  }
  if (run) bridge.runStore.update(run.id, (current) => {
    if (current.state !== 'dispatching') return
    current.state = attempted ? 'interrupted' : 'failed'
    if (attempted) current.interruptedAt = Date.now()
    else current.settledAt = Date.now()
    current.error = error instanceof Error ? error.message : String(error)
  })
}

export function assertDispatchLease(lease: { owns: () => boolean }): void {
  if (!lease.owns()) throw new Error('Agent 运行状态已改变，请重试')
}

/** Acceptance is not completion. Only an event-free handled dispatch owns the busy reservation. */
export async function dispatchPrompt(
  bridge: DispatchPort,
  backend: BackendRecord, runId: string, message: string, images?: ImageContent[],
  lease = bridge.reserveDispatch(backend), onInvoke?: () => void, beforeInvoke?: () => void,
  onAccepted?: NativeSendAccepted
): Promise<void> {
  bridge.assertDispatchLease(lease)
  if (capabilityNeedsApplication(backend)) throw new Error('能力开关尚未应用，输入保持未发送')
  if (backend.promptDispatch || backend.controlDispatchPromises?.size) throw new Error('上一条输入的派发仍在收尾，请稍后再试')
  beforeInvoke?.()
  const lifecycle = bridge.dispatchLifecycle(backend)
  const generation = lifecycle.generation
  const token = lifecycle.token
  const client = backend.client
  // Never let agent_start adopt an unrelated, still-local queued message.
  backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== runId)
  backend.activeRunId = runId
  backend.turnInterrupted = false
  backend.queueAutoReady = false
  // Rejections are recovered only by the caller's original lease; an event
  // or replacement may already own the backend by the time this rejects.
  type Disposition = Awaited<ReturnType<BackendRecord['client']['prompt']>>
  let accept!: (value: Disposition) => void
  let reject!: (error: unknown) => void
  const pending = new Promise<Disposition>((resolve, fail) => { accept = resolve; reject = fail })
  const slot: NonNullable<BackendRecord['promptDispatch']> = { promise: pending, runId }
  backend.promptDispatch = slot
  try {
    // Register before invoking RPC: synchronous lifecycle events must see it.
    bridge.runStore.update(runId, (run) => { run.dispatchedAt ??= Date.now() })
    onInvoke?.()
    if (backend.capability) backend.capability.runPending = true
    try { void client.prompt(message, images).then(accept, reject) } catch (error) { reject(error) }
    const disposition = await pending
    onAccepted?.(disposition === 'handled' ? 'handled' : undefined)
    if (!bridge.backendStillOwned(backend) || backend.client !== client) return
    bridge.runStore.update(runId, (run) => {
      run.dispatchedAt ??= Date.now()
      if (disposition === 'handled' && (run.state === 'dispatching' || run.state === 'running')) {
        run.state = 'discarded'
        run.settledAt = Date.now()
        run.stopReason = 'input-handled'
      }
    })
    if (disposition !== 'handled') return
    // Independent extension work cannot prove this handled input completed.
    if (backend.queueSettledRunId === runId) {
      // Keep the real settle identity for receipt cleanup, without authorizing FIFO dispatch.
      backend.queueAutoReady = false
    }
    if (backend.activeRunId !== runId) return
    backend.activeRunId = undefined
    if (lifecycle.token !== token || lifecycle.generation !== generation) return
    if (backend.capability) backend.capability.runPending = false
    backend.queueAutoReady = false
    lifecycle.token = undefined
    backend.busy = Boolean(backend.controlDispatchPromises?.size || backend.steeringDispatchPromises?.size
      || backend.runCompletionPromise || backend.checkpointCreatePromise || backend.checkpointRefreshPromise)
    backend.localQueueDispatching = false
    bridge.pushQueueSnapshot(backend)
    bridge.pushRunningSessionPaths()
    bridge.dispatchNextLocalFollowUp(backend)
  } catch (error) {
    if (bridge.backendStillOwned(backend) && backend.client === client && backend.promptDispatch === slot
      && (backend.activeRunId === runId || backend.queueSettledRunId === runId)) {
      bridge.interruptOwnedTurn(backend, runId)
    }
    throw error
  } finally {
    if (bridge.backendStillOwned(backend) && backend.client === client && backend.promptDispatch === slot) {
      backend.promptDispatch = undefined
      const settledHere = slot.settledGeneration !== undefined
        && slot.settledGeneration === bridge.dispatchLifecycle(backend).generation
        && bridge.dispatchLifecycle(backend).token === token
      if (settledHere && !backend.activeRunId && !backend.compacting
        && !backend.controlDispatchPromises?.size && !backend.steeringDispatchPromises?.size
        && !backend.runCompletionPromise && !backend.checkpointCreatePromise
        && !backend.checkpointRefreshPromise) backend.busy = false
      if (settledHere) bridge.dispatchNextLocalFollowUp(backend)
      bridge.scheduleCapabilityApplications()
      bridge.pushRunningSessionPaths()
    }
  }
}

export async function dispatchSteering(
  bridge: DispatchPort,
  backend: BackendRecord, message: string, images: ImageContent[], marker: symbol, runId?: string,
  onAccepted?: NativeSendAccepted, onInvoked?: () => void
): Promise<void> {
  if (backend.capability?.applyPromise) throw new Error('能力开关应用中，未插入消息')
  const client = backend.client
  type Disposition = Awaited<ReturnType<BackendRecord['client']['steer']>>
  let accept!: (value: Disposition) => void
  let reject!: (error: unknown) => void
  const receipt = new Promise<Disposition>((resolve, fail) => { accept = resolve; reject = fail })
  backend.steeringDispatchPromises ??= new Set()
  backend.steeringDispatchPromises.add(receipt)
  try {
    // Register before invoking RPC, including synchronously emitted settlement.
    onInvoked?.()
    try { void client.steer(message, images).then(accept, reject) } catch (error) { reject(error) }
    const disposition = await receipt
    onAccepted?.(disposition === 'handled' ? 'handled' : undefined)
    if (disposition !== 'handled' || !bridge.backendStillOwned(backend) || backend.client !== client) return
    if (runId) {
      backend.companionRunIds = backend.companionRunIds?.filter((id) => id !== runId)
      bridge.runStore.update(runId, (run) => {
        if (run.state !== 'running' && run.state !== 'dispatching') return
        run.state = 'discarded'
        run.settledAt = Date.now()
        run.stopReason = 'input-handled'
      })
    }
    if (bridge.backendStillOwned(backend) && bridge.backendQueue(backend).unmark(marker)) bridge.pushQueueSnapshot(backend)
  } finally {
    backend.steeringDispatchPromises.delete(receipt)
    bridge.scheduleCapabilityApplications()
  }
}
