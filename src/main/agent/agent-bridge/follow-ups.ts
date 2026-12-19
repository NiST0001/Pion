import { resolve } from 'node:path'
import { capabilityNeedsApplication } from '../capability-state'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import type { ImageContent, QueuedMessageEditRequest, QueuedMessageEditResult } from '../../../shared/types'
import { QueuedMessageTargetError } from '../../../shared/types'
import { BackendQueue, hasRunDispatchEvidence, usesNativeQueueFence } from './queue'
import { EVENT_CHANNEL } from '../constants'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type FollowUpsPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'applyDesiredMode' | 'assertDispatchLease'
  | 'assertHistoryAvailable' | 'assertSessionLoadAllowed' | 'backendEventSources' | 'backendPool'
  | 'backendQueue' | 'backendStillOwned' | 'canPublishNativeScopedEvent' | 'captureSessionInfoScope'
  | 'desiredModes' | 'dispatchLifecycle' | 'dispatchNextLocalFollowUp' | 'dispatchPrompt'
  | 'dispatchSteering' | 'getActiveBackend' | 'getProjectTrust' | 'interruptOwnedTurn'
  | 'interruptQueuedDispatch' | 'nativeBackendAvailable' | 'prepareQueuedRunForDispatch'
  | 'projectedQueueSnapshot' | 'promoteLocalFollowUp' | 'pushQueueSnapshot' | 'queuedMessageTarget'
  | 'queues' | 'recoverPromptFailure' | 'reserveDispatch' | 'runStore' | 'scheduleCapabilityApplications'
  | 'sessionInfoScopeOwned' | 'stopping' | 'syncBackendSession' | 'win'
>

export function backendQueue(bridge: FollowUpsPort, backend: BackendRecord): BackendQueue {
  bridge.queues ??= new WeakMap()
  let queue = bridge.queues.get(backend)
  if (!queue) {
    queue = new BackendQueue(backend)
    bridge.queues.set(backend, queue)
  }
  return queue
}

function rememberQueueAdmissionError(bridge: FollowUpsPort, backend: BackendRecord, runId: string): void {
  const run = bridge.runStore.get(runId)
  if (bridge.backendStillOwned(backend)) bridge.backendQueue(backend).rememberError(runId, run)
}

export function pushQueueSnapshot(bridge: FollowUpsPort, backend: BackendRecord): void {
  if (bridge.activeKey === backend.key) {
    if (!bridge.backendStillOwned(backend)) return
    bridge.win?.webContents.send(EVENT_CHANNEL, { type: 'queue_update', ...bridge.projectedQueueSnapshot(backend) })
    return
  }
  // Local changes can complete while another session is active. Use the
  // registered SDK source and the backend's own queue scope, not selection.
  const source = bridge.backendEventSources?.get(backend)
  const { capability, sessionPath, liveState } = backend
  const capabilityEpoch = capability?.epoch
  const win = bridge.win
  const ownsScope = () => source && source.cwd === backend.cwd && backend.phase === 'running'
    && backend.sessionPath === sessionPath && backend.liveState === liveState
    && bridge.canPublishNativeScopedEvent(backend, source.client, capability, capabilityEpoch)
    && win && bridge.win === win && !win.isDestroyed?.() && !win.webContents.isDestroyed?.()
    && !win.webContents.mainFrame?.detached
  if (!sessionPath || !liveState || !win || !ownsScope()) return
  const queue = bridge.projectedQueueSnapshot(backend)
  if (ownsScope()) win.webContents.send(EVENT_CHANNEL, { type: 'queue_update', ...queue })
}

export function completeCompanionRuns(
  bridge: FollowUpsPort,
  backend: BackendRecord,
  terminal: 'completed' | 'aborted' | 'failed' | 'interrupted',
  settledAt: number
): void {
  const ids = backend.companionRunIds?.splice(0) ?? []
  for (const id of ids) {
    bridge.runStore.update(id, (run) => {
      run.state = terminal
      run.settledAt = settledAt
      run.liveUsage = undefined
    })
  }
}

export function dispatchNextLocalFollowUp(bridge: FollowUpsPort, backend: BackendRecord): void {
  if (capabilityNeedsApplication(backend)) {
    bridge.scheduleCapabilityApplications()
    return // Settings application has priority over the next FIFO item.
  }
  if (
    !bridge.backendStillOwned(backend)
    || backend.compacting
    || backend.busy
    || backend.localQueueDispatchPromise
    || backend.promptDispatch
    || backend.steeringDispatchPromises?.size
    || backend.controlDispatchPromises?.size
    || backend.localQueueDispatching
    || backend.queueAutoReady !== true
    || (backend.queueSettledGeneration !== undefined
      && backend.queueSettledGeneration !== bridge.dispatchLifecycle(backend).generation)
    || backend.runCompletionPromise
    || backend.checkpointCreatePromise
    || backend.checkpointRefreshPromise
    || (backend.localFollowUps?.length ?? 0) === 0
  ) return
  const lease = bridge.reserveDispatch(backend)
  let invoked = false
  backend.localQueueDispatching = true
  backend.busy = true
  const promise = (async (): Promise<void> => {
    const localFollowUps = backend.localFollowUps ?? []
    const item = localFollowUps.shift()
    if (!item) {
      backend.busy = false
      backend.localQueueDispatching = false
      return
    }
    bridge.pushQueueSnapshot(backend)
    let stateError: unknown
    const state = await backend.client.getState().catch((error: unknown) => { stateError = error; return null })
    if (!lease.owns() || backend.compacting || backend.controlDispatchPromises?.size
      || backend.queueAutoReady !== true || !state || state.isStreaming || state.isCompacting) {
      if (!lease.ownsReservation()) return
      if (!localFollowUps.some((queued) => queued.runId === item.runId)) localFollowUps.unshift(item)
      if (lease.owns() && state && !state.isStreaming && !state.isCompacting && !backend.compacting
        && !backend.controlDispatchPromises?.size) {
        backend.busy = false
      }
      if (!state && lease.owns()) {
        backend.busy = Boolean(backend.controlDispatchPromises?.size)
        // A failed state read must not spin the dispatcher indefinitely.
        backend.queueAutoReady = false
        bridge.runStore.update(item.runId, (run) => {
          if (run.state === 'queued' && !hasRunDispatchEvidence(run)) {
            run.error = stateError instanceof Error ? stateError.message : '读取 Agent 状态失败，排队消息保持未发送'
          }
        })
        rememberQueueAdmissionError(bridge, backend, item.runId)
      }
      backend.localQueueDispatching = false
      bridge.pushQueueSnapshot(backend)
      return
    }
    bridge.pushQueueSnapshot(backend)
    try {
      await bridge.applyDesiredMode(backend, lease)
      bridge.assertDispatchLease(lease)
      bridge.prepareQueuedRunForDispatch(backend, item.runId)
      bridge.assertDispatchLease(lease)
      if (backend.queueAutoReady !== true) throw new Error('运行状态已改变，消息未发送')
      await bridge.dispatchPrompt(backend, item.runId, item.text, item.images, lease, () => { invoked = true })
    } catch (error) {
      if (invoked) {
        bridge.recoverPromptFailure(backend, lease, bridge.runStore.get(item.runId), error)
        return
      }
      if (!lease.ownsReservation()) return
      const current = bridge.runStore.get(item.runId)
      if (!current || (current.state !== 'queued' && current.state !== 'dispatching')
        || hasRunDispatchEvidence(current)) return
      if (!lease.owns()) {
        if (!localFollowUps.some((queued) => queued.runId === item.runId)) localFollowUps.unshift(item)
        bridge.runStore.update(item.runId, (run) => {
          // Preparation can yield before prompt is invoked. No event was
          // allowed to adopt this still-local item, so undo only its ledger.
          if ((run.state === 'dispatching' || run.state === 'queued') && !hasRunDispatchEvidence(run)) {
            run.state = 'queued'
            run.error = error instanceof Error ? error.message : String(error)
          }
        })
        bridge.pushQueueSnapshot(backend)
        return
      }
      backend.activeRunId = undefined
      backend.busy = Boolean(backend.controlDispatchPromises?.size)
      // Only a local preparation failure, before the RPC call, is unsent.
      backend.pendingRunIds = [item.runId, ...backend.pendingRunIds.filter((id) => id !== item.runId)]
      localFollowUps.unshift(item)
      backend.localQueueDispatching = false
      backend.queueAutoReady = false
      bridge.runStore.update(item.runId, (run) => {
        if ((run.state !== 'dispatching' && run.state !== 'queued') || hasRunDispatchEvidence(run)) return
        run.state = 'queued'
        run.error = error instanceof Error ? error.message : String(error)
      })
      rememberQueueAdmissionError(bridge, backend, item.runId)
      bridge.pushQueueSnapshot(backend)
    }
  })().finally(() => {
    if (backend.localQueueDispatchPromise !== promise || !bridge.backendStillOwned(backend)) return
    backend.localQueueDispatchPromise = undefined
    backend.localQueueDispatching = false
    if (
      bridge.backendStillOwned(backend)
      && !backend.localQueueDispatching
      && backend.queueAutoReady === true
      && !backend.runCompletionPromise
      && !backend.busy
      && !backend.compacting
      && (backend.localFollowUps?.length ?? 0) > 0
    ) {
      bridge.dispatchNextLocalFollowUp(backend)
    }
  })
  backend.localQueueDispatchPromise = promise
}

export async function promoteLocalFollowUp(
  bridge: FollowUpsPort,
  backend: BackendRecord, index: number, ownsTarget: (ownControl?: Promise<unknown>) => boolean = () => bridge.backendStillOwned(backend),
  nativeGuard?: { sessionId: string; assertCurrent(): void }
): Promise<void> {
  const client = backend.client
  const path = backend.sessionPath
  const assertTarget = (ownControl?: Promise<unknown>) => {
    if (!ownsTarget(ownControl)) throw new QueuedMessageTargetError('排队消息所属后端已退休')
    if (!nativeGuard) return
    nativeGuard.assertCurrent()
    bridge.assertHistoryAvailable()
    bridge.assertSessionLoadAllowed(path)
    if (capabilityNeedsApplication(backend)) {
      throw new Error('Native queued send conflicts with a session operation')
    }
    if (bridge.getProjectTrust(backend.cwd).decision !== 'trusted') throw new Error('Native queued send requires project trust')
  }
  assertTarget()
  if (capabilityNeedsApplication(backend)) { bridge.scheduleCapabilityApplications(); throw new Error('能力开关尚未应用，排队消息未发送') }
  const localFollowUps = backend.localFollowUps ?? []
  const item = localFollowUps[index]
  if (!item) throw new Error('排队消息已被发送或移除')
  const queued = bridge.runStore.get(item.runId)
  if (!queued || queued.state !== 'queued' || hasRunDispatchEvidence(queued)) {
    throw new Error('该消息已开始派发，不能作为未发送消息重发')
  }
  const reservation = bridge.reserveDispatch(backend)
  const lease = { ...reservation, owns: () => reservation.owns() && ownsTarget() }
  // Leave the captured row in FIFO until actual admission. A different
  // dispatch, removal or append can win while the state read is pending.
  const currentIndex = () => backend.localFollowUps === localFollowUps ? localFollowUps.indexOf(item) : -1
  const assertLocal = () => {
    const run = bridge.runStore.get(item.runId)
    if (currentIndex() < 0 || !run || run.cwd !== backend.cwd || run.sessionPath !== backend.sessionPath
      || (run.state !== 'queued' && run.state !== 'dispatching') || hasRunDispatchEvidence(run)) {
      throw new QueuedMessageTargetError('排队消息已被发送或移除')
    }
  }
  const assertState = (state: Awaited<ReturnType<RpcClient['getState']>>, idle: boolean) => {
    if (!nativeGuard) return
    if (state.sessionId !== nativeGuard.sessionId || state.sessionFile !== path) {
      throw new QueuedMessageTargetError('Native queued send session identity changed')
    }
    if (idle && (!state.model?.id || !state.model.provider || state.isStreaming || state.isCompacting)) {
      throw new Error('Native queued send requires an idle runtime with a live model')
    }
  }
  const state = await client.getState().catch(() => null)
  assertTarget()
  assertLocal()
  if (
    !lease.owns()
    || !state
    || state.isCompacting
    || backend.compacting
    || backend.runCompletionPromise
    || backend.localQueueDispatchPromise
    || backend.promptDispatch
    || (nativeGuard && backend.localQueueDispatching)
    || (backend.busy && !state.isStreaming)
  ) {
    if (!state && lease.owns()) {
      bridge.runStore.update(item.runId, run => {
        if (run.state === 'queued' && !hasRunDispatchEvidence(run)) run.error = '读取 Agent 状态失败，排队消息保持未发送'
      })
      rememberQueueAdmissionError(bridge, backend, item.runId)
      bridge.pushQueueSnapshot(backend)
    }
    throw new Error('当前 Agent 正在切换运行状态，请稍后再次发送该消息')
  }
  assertState(state, !state.isStreaming)
  if (state.isStreaming) {
    if (backend.capability?.applyPromise) throw new Error('能力开关应用中，未插入消息')
    localFollowUps.splice(currentIndex(), 1)
    backend.busy = true
    backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== item.runId)
    backend.companionRunIds ??= []
    backend.companionRunIds.push(item.runId)
    bridge.runStore.update(item.runId, (run) => {
      run.state = 'running'
      run.dispatchedAt ??= Date.now()
      run.agentStartedAt ??= Date.now()
      run.error = undefined
    })
    const marker = bridge.backendQueue(backend).mark(item.text)
    const activeRunId = backend.activeRunId
    try {
      const steering = bridge.dispatchSteering(backend, item.text, item.images, marker, item.runId)
      bridge.pushQueueSnapshot(backend)
      await steering
    } catch (error) {
      if (!reservation.ownsReservation() || backend.activeRunId !== activeRunId || !backend.companionRunIds?.includes(item.runId)
        || !bridge.backendQueue(backend).hasMarker(marker)) throw error
      // steer was invoked; a transport error cannot make this input local
      // again. Retain the companion ledger for actual lifecycle settlement.
      // Keep this direct-insertion marker: an uncertain RPC response does
      // not turn its native steering entry into a visible unsent message.
      bridge.runStore.update(item.runId, (run) => {
        if (run.state !== 'running' && run.state !== 'dispatching') return
        run.state = 'interrupted'
        run.interruptedAt = Date.now()
        run.error = error instanceof Error ? error.message : String(error)
      })
      bridge.interruptOwnedTurn(backend)
      throw error
    }
    return
  }

  const assertIdleAdmission = (ownControl?: Promise<unknown>) => {
    assertTarget(ownControl)
    bridge.assertDispatchLease(reservation)
    assertLocal()
    if (nativeGuard && (backend.activeRunId || backend.compacting || backend.promptDispatch
      || backend.runCompletionPromise || backend.checkpointCreatePromise || backend.checkpointRefreshPromise)) {
      throw new Error('Native queued send runtime is no longer idle')
    }
  }
  assertIdleAdmission()
  backend.localQueueDispatching = true
  backend.busy = true
  let invoked = false
  try {
    const needsMode = backend.modePrimed !== (bridge.desiredModes.get(backend.key) ?? 'build')
    const readIdleState = nativeGuard ? async () => {
      assertIdleAdmission()
      const current = await client.getState()
      assertIdleAdmission()
      assertState(current, true)
    } : undefined
    await bridge.applyDesiredMode(backend, lease, undefined, assertIdleAdmission, readIdleState)
    assertIdleAdmission()
    if (needsMode) await readIdleState?.()
    bridge.prepareQueuedRunForDispatch(backend, item.runId)
    const prompt = bridge.dispatchPrompt(backend, item.runId, item.text, item.images, lease, () => { invoked = true }, () => {
      assertIdleAdmission()
      localFollowUps.splice(currentIndex(), 1)
    })
    if (invoked) bridge.pushQueueSnapshot(backend)
    await prompt
  } catch (error) {
    if (invoked) {
      bridge.recoverPromptFailure(backend, lease, bridge.runStore.get(item.runId), error)
      throw error
    }
    if (!reservation.ownsReservation()) throw error
    backend.localQueueDispatching = false
    if (reservation.owns()) {
      backend.busy = Boolean(backend.controlDispatchPromises?.size || backend.steeringDispatchPromises?.size)
      backend.queueAutoReady = false
    }
    if (currentIndex() < 0 || backend.sessionPath !== path) throw error
    bridge.runStore.update(item.runId, (run) => {
      if (run.state !== 'dispatching' && run.state !== 'queued') return
      if (hasRunDispatchEvidence(run)) return
      run.state = 'queued'
      run.error = error instanceof Error ? error.message : String(error)
    })
    if (reservation.owns()) rememberQueueAdmissionError(bridge, backend, item.runId)
    bridge.pushQueueSnapshot(backend)
    throw error
  }
}

export function queuedMessageTarget(
  bridge: FollowUpsPort,
  request: QueuedMessageEditRequest, ownerId: number, allowRetainedEdit = false
) {
  if (!bridge.win || bridge.win.webContents.id !== ownerId || bridge.win.isDestroyed?.()
    || bridge.win.webContents.isDestroyed?.()) throw new QueuedMessageTargetError('只允许所属主窗口操作排队消息')
  const nativeFence = usesNativeQueueFence(request)
  // A native card carries its exact existing runtime receipt. Electron's
  // legacy requests remain tied to the active selection.
  const candidates = nativeFence
    ? [...bridge.backendPool.values()].filter(candidate => candidate.liveState?.backendId === request.backendId)
    : []
  const backend = nativeFence ? (candidates.length === 1 ? candidates[0] : null) : bridge.getActiveBackend()
  const target = request.sessionFile === undefined ? undefined : resolve(request.sessionFile)
  if (!backend || !bridge.backendStillOwned(backend) || backend.phase !== 'running'
    || bridge.stopping
    || backend.historyMutation || backend.historyStopFailed
    || (nativeFence && (!bridge.nativeBackendAvailable(backend) || !target))
    || resolve(request.cwd) !== backend.cwd || (!nativeFence && bridge.activeCwd !== backend.cwd)
    || target !== backend.sessionPath || (!nativeFence && bridge.activeSessionPath !== backend.sessionPath)) {
    throw new QueuedMessageTargetError('会话已切换，请刷新排队消息后重试')
  }
  return bridge.backendQueue(backend).target(request, bridge.runStore.get(request.runId), allowRetainedEdit)
}

/** Read the same private run payload as edit, without taking it out of the queue. */
export function queuedMessageImage(bridge: FollowUpsPort, request: QueuedMessageEditRequest, ownerId: number, imageIndex: number): ImageContent {
  const { run } = bridge.queuedMessageTarget(request, ownerId)
  const image = run.prompt.images[imageIndex]
  if (!image) throw new QueuedMessageTargetError('排队消息中的图像已失效')
  return image
}

/** No await or SDK call: take the original payload under its real run identity. */
export function editQueuedMessage(
  bridge: FollowUpsPort,
  request: QueuedMessageEditRequest, ownerId: number
): QueuedMessageEditResult {
  const { backend, items, index, run, retainedEdit } = bridge.queuedMessageTarget(request, ownerId, true)
  // The root payload is authoritative; never reconstruct attachments from a
  // display placeholder, body text, or the SDK's native queue.
  const result = { runId: run.id, text: run.prompt.message,
    images: run.prompt.images.map((image) => ({ ...image })) }
  if (retainedEdit) return result
  bridge.runStore.update(run.id, (current) => {
    current.state = 'discarded'
    current.stopReason = 'queue-edited'
    current.error = undefined
    current.settledAt = Date.now()
  })
  items.splice(index, 1)
  backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== run.id)
  bridge.pushQueueSnapshot(backend)
  return result
}

/** Local queue mutations never start a backend or interpret a stale row index. */
export async function moveQueuedMessage(
  bridge: FollowUpsPort,
  request: QueuedMessageEditRequest, toRunId: string, ownerId: number
): Promise<void> {
  const { backend, items, index } = bridge.queuedMessageTarget(request, ownerId)
  const { index: destination } = bridge.queuedMessageTarget({ ...request, runId: toRunId }, ownerId)
  if (index === destination) return
  const [item] = items.splice(index, 1)
  items.splice(destination, 0, item)
  // Keep non-local SDK slots in place while moving the original queued records.
  const ids = new Set(items.map(row => row.runId))
  let i = 0
  backend.pendingRunIds = backend.pendingRunIds.map(id => ids.has(id) ? items[i++].runId : id)
  bridge.pushQueueSnapshot(backend)
}

export async function removeQueuedMessage(
  bridge: FollowUpsPort,
  request: QueuedMessageEditRequest, ownerId: number
): Promise<void> {
  const { backend, items, index, run } = bridge.queuedMessageTarget(request, ownerId)
  items.splice(index, 1)
  backend.pendingRunIds = backend.pendingRunIds.filter(id => id !== run.id)
  bridge.runStore.update(run.id, current => {
    current.state = 'discarded'
    current.error = undefined
    current.settledAt = Date.now()
  })
  bridge.pushQueueSnapshot(backend)
}

export async function sendQueuedMessage(
  bridge: FollowUpsPort,
  request: QueuedMessageEditRequest, ownerId: number,
  nativeGuard?: { sessionId: string; assertCurrent: () => void }
): Promise<void> {
  if (nativeGuard && (request?.backendId === undefined || !nativeGuard.sessionId)) {
    throw new QueuedMessageTargetError('Native queued send requires a session and backend identity')
  }
  const { backend, index } = bridge.queuedMessageTarget(request, ownerId)
  const scope = bridge.captureSessionInfoScope(backend)
  const path = backend.sessionPath
  const win = bridge.win
  const backendId = backend.liveState?.backendId
  const ownsTarget = (ownControl?: Promise<unknown>) => request.backendId === undefined || (bridge.win === win
    && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.()
    && !win?.webContents.mainFrame?.detached && !backend.historyMutation && !backend.historyStopFailed
    && bridge.nativeBackendAvailable(backend) && bridge.sessionInfoScopeOwned(backend, scope)
    && (!backend.controlDispatchPromises?.size || (ownControl !== undefined
      && backend.controlDispatchPromises.size === 1 && backend.controlDispatchPromises.has(ownControl)))
    && !backend.steeringDispatchPromises?.size && backend.sessionPath === path && backend.liveState?.backendId === backendId)
  await bridge.promoteLocalFollowUp(backend, index, ownsTarget, nativeGuard)
  if (bridge.backendStillOwned(backend) && ownsTarget()) {
    // A late selection retirement suppresses publication, not the fact that
    // this input was already admitted on the captured client.
    try { nativeGuard?.assertCurrent() } catch { return }
    await bridge.syncBackendSession(backend)
  }
}

/** Only genuinely unsent queued runs return to the live queue on activation.
    Dispatch attempts remain recovery records, never automatic replays. */
export function restoreQueuedRuns(bridge: FollowUpsPort, backend: BackendRecord): void {
  if (backend.queueRestored) return
  backend.queueRestored = true
  const queued = bridge.runStore.queuedRuns(backend.cwd, backend.sessionPath)
  if (queued.length === 0) {
    bridge.pushQueueSnapshot(backend)
    return
  }
  // Restoring a snapshot supplies no evidence that its previous writer settled.
  backend.queueAutoReady = false
  backend.localFollowUps ??= []
  const existing = new Set(backend.localFollowUps.map((item) => item.runId))
  for (const run of queued) {
    if (bridge.interruptQueuedDispatch(run).state !== 'queued') {
      backend.localFollowUps = backend.localFollowUps.filter((item) => item.runId !== run.id)
      backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== run.id)
      continue
    }
    if (existing.has(run.id)) continue
    backend.localFollowUps.push({ runId: run.id, text: run.prompt.message, images: run.prompt.images })
  }
  bridge.pushQueueSnapshot(backend)
}
