import { ONEIRON_TOOLS } from '../../../shared/capabilities'
import { resolve } from 'node:path'
import type { AgentHostServices } from '../../../host/agent-host'
import { IMAGE_GENERATION_TOOL_NAME } from '../../../shared/image-generation'
import { generatedImageBridgeReceipt } from '../generated-image-bridge-receipt'
import { attachPolicyOwnerPipe } from '../../../host/policy-pipe'
import type { Duplex } from 'node:stream'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import { applyBackendEvent } from '../backend-events'
import { SessionNotificationTurn } from '../session-notification'
import { LiveSessionProjection } from '../live-session-state'
import { projectAgentDisplay } from './display-projection'
import { EVENT_CHANNEL, STATE_REFRESH_EVENTS } from '../constants'
import type { BackendRecord } from '../types'
import {
  NATIVE_USER_APPEND_ENTRY, nativeAppendIdentity, nativeUserAppendStart
} from '../../../host/native/conversation/history-live-evidence'
import type { BridgeRuntime } from './runtime'

type BackendEventsPort = Pick<BridgeRuntime,
  | 'activeKey' | 'activeSessionPath' | 'attachOwnedPolicyPipe' | 'authorizeRuntimeExecution'
  | 'backendEventSources' | 'backendPool' | 'backendStillOwned' | 'canPublishNativeScopedEvent'
  | 'captureGeneratedImageBranch' | 'captureLiveMessageIdentityScope' | 'captureLiveMessageRuntime'
  | 'captureNativeUnreadCompletion' | 'capturePendingScope' | 'clearSubagentPermissions'
  | 'clearToolPermissionRequest' | 'completeCompanionRuns' | 'consumePrivateWidget' | 'desiredModes'
  | 'dispatchLifecycle' | 'dispatchNextLocalFollowUp' | 'generatedImageRuntimeGenerations'
  | 'generatedImages' | 'handleExtensionUiRequest' | 'host' | 'hostServicesClosing'
  | 'invalidateNotificationName' | 'nativeBackendAvailable' | 'nativeGeneratedImageObserver'
  | 'nativeStderrSources' | 'notificationNameEpochs' | 'notificationRun' | 'notificationSessionContext'
  | 'notificationTurns' | 'pendingRequests' | 'policyPendingScopes' | 'policyPipes'
  | 'projectedQueueSnapshot' | 'publishNativeModelMetadataHint' | 'pushRunningSessionPaths'
  | 'pushSessionInfo' | 'pushUnreadSessions' | 'refreshSidebarSessions' | 'releaseSettledBackend'
  | 'retryKnownCapabilityApplication' | 'runStore' | 'scheduleCapabilityApplications' | 'sdkPaths'
  | 'sdkRoot' | 'sessionCompletedListeners' | 'sessionCompletionNotice' | 'sessionListCache'
  | 'setActiveBackendStatus' | 'stopping' | 'syncBackendSession' | 'trackBackendEvent'
  | 'unreadGeneration' | 'unreadSessionPaths' | 'usageLedger' | 'win'
>

export function canPublishNativeScopedEvent(
  bridge: BackendEventsPort,
  backend: BackendRecord, client: RpcClient, capability: BackendRecord['capability'], capabilityEpoch: object | undefined
): boolean {
  return bridge.host?.nativeScopedEvents === true && !bridge.hostServicesClosing
    && bridge.backendStillOwned(backend) && backend.client === client
    && backend.capability === capability && backend.capability?.epoch === capabilityEpoch
}

export function publishNativeModelMetadataHint(
  bridge: BackendEventsPort,
  backend: BackendRecord, client: RpcClient, capability: BackendRecord['capability'], epoch: object | undefined,
  live: LiveSessionProjection, type: 'model_change' | 'thinking_level_change', advanceRevision = false
): void {
  if (backend.liveState !== live || !bridge.canPublishNativeScopedEvent(backend, client, capability, epoch)) return
  // SDK events already advance live revision in record(). A silent setter
  // can mark metadata dirty so Rust reads the actual state.
  if (advanceRevision) live.revision++
  bridge.win?.webContents.send(EVENT_CHANNEL, {
    type: 'entry_appended', entry: { type }, _pionLive: live.metadata(backend.cwd, backend.sessionPath)
  })
}

function notifySessionCompleted(bridge: BackendEventsPort, backend: BackendRecord) {
  if (backend.localFollowUps?.length) return
  const notice = bridge.sessionCompletionNotice(backend)
  const scope = bridge.capturePendingScope(backend)
  const nameEpoch = bridge.notificationNameEpochs?.get(backend)
  const assertSource = () => {
    const lifecycle = bridge.dispatchLifecycle(backend)
    // Normal settlement may clear activeRunId synchronously. A later
    // dispatch/steer still changes the original lifecycle reservation.
    if (!bridge.backendStillOwned(backend) || scope.client !== backend.client
      || (backend.activeRunId != null && backend.activeRunId !== scope.runId)
      || scope.generation !== lifecycle.generation || scope.token !== lifecycle.token
      || notice.cwd !== backend.cwd || notice.sessionPath !== backend.sessionPath
      || (notice.sessionName && nameEpoch !== bridge.notificationNameEpochs?.get(backend))
      || (backend.localFollowUps?.length ?? 0) > 0) {
      throw new Error('Native completion notification source retired')
    }
  }
  for (const listener of bridge.sessionCompletedListeners) {
    try {
      listener(notice, assertSource)
    } catch (error) {
      console.error('[oneiron] session completion listener failed:', error)
    }
  }
}

function settleBackendTurn(
  bridge: BackendEventsPort,
  backend: BackendRecord, client: RpcClient, capability: BackendRecord['capability'], capabilityEpoch: object | undefined,
  settledRunId: string | undefined, nativeUnread: boolean, unread: ReturnType<BridgeRuntime['captureNativeUnreadCompletion']>
) {
  if (backend.capability) backend.capability.runPending = false
  const terminal = backend.completionState ?? 'interrupted'
  if (backend.promptDispatch && backend.promptDispatch.runId === settledRunId) {
    backend.promptDispatch.settledGeneration = bridge.dispatchLifecycle(backend).generation
    // Even a settled SDK run cannot release a still-pending RPC receipt.
    backend.busy = true
  }
  backend.queueSettledRunId = settledRunId
  backend.queueSettledGeneration = bridge.dispatchLifecycle(backend).generation
  const settledSessionPath = nativeUnread ? unread?.sessionPath : backend.sessionPath ? resolve(backend.sessionPath) : undefined
  // GPUI owns visibility and read receipts. The selected backend can be behind
  // another tab, an inactive window, or a manually scrolled transcript.
  if ((terminal === 'completed' || terminal === 'failed') && settledSessionPath
    && (nativeUnread || settledSessionPath !== bridge.activeSessionPath)) {
    if (unread && unread.runId === settledRunId && backend.activeRunId == null
      && bridge.canPublishNativeScopedEvent(backend, client, capability, capabilityEpoch)
      && unread.cwd === backend.cwd && unread.sessionPath === backend.sessionPath) {
      const generation = ++bridge.unreadGeneration
      const previous = bridge.unreadSessionPaths.get(settledSessionPath)
      const { cwd, sessionId, title, completionPreview } = unread
      // The counter is cumulative only within a positively identified session incarnation.
      const prior = sessionId && previous?.cwd === cwd && previous.sessionId === sessionId ? previous : undefined
      bridge.unreadSessionPaths.set(settledSessionPath, { generation, cwd, sessionId, title,
        firstGeneration: prior?.firstGeneration ?? generation, completionCount: (prior?.completionCount ?? 0) + 1,
        completionPreview: terminal === 'completed' ? completionPreview : undefined })
      bridge.pushUnreadSessions()
    } else if (!nativeUnread && !bridge.unreadSessionPaths.has(settledSessionPath)) {
      const sdkIdentity = bridge.nativeStderrSources?.get(backend)
      const context = bridge.notificationSessionContext(backend)
      const sessionId = context?.sessionId ?? (sdkIdentity?.client === client && sdkIdentity.path === settledSessionPath ? sdkIdentity.id : undefined)
      bridge.unreadSessionPaths.set(settledSessionPath, { generation: ++bridge.unreadGeneration, cwd: backend.cwd,
        sessionId, title: context?.sessionName })
      bridge.pushUnreadSessions()
    }
  }
  bridge.completeCompanionRuns(backend, terminal, Date.now())
  backend.completionState = undefined
  backend.localQueueDispatching = false
  // Every truly settled owned turn releases one FIFO item, regardless of outcome.
  backend.queueAutoReady = !!settledRunId
  const completionGeneration = bridge.dispatchLifecycle(backend).generation
  // Failed/aborted runs may still own checkpoint work. Wait for its actual
  // receipt as well; rejecting a completed receipt does not reopen the turn.
  const pendingCompletion = [backend.runCompletionPromise,
    backend.checkpointCreatePromise, backend.checkpointRefreshPromise,
    ...(backend.steeringDispatchPromises ?? []), ...(backend.controlDispatchPromises ?? [])].filter(Boolean)
  if (backend.controlDispatchPromises?.size) backend.busy = true
  const completionPromise = pendingCompletion.length > 0
    ? Promise.allSettled(pendingCompletion).then(() => undefined) : undefined
  if (completionPromise) {
    backend.runCompletionPromise = completionPromise
    void completionPromise.then(() => {
      if (!bridge.backendStillOwned(backend) || backend.client !== client
        || backend.runCompletionPromise !== completionPromise) return
      backend.runCompletionPromise = undefined
      bridge.pushRunningSessionPaths()
      bridge.releaseSettledBackend(backend, client, completionGeneration, settledRunId)
    })
  } else {
    bridge.dispatchNextLocalFollowUp(backend)
  }
}

function publishUserAppend(bridge: BackendEventsPort, backend: BackendRecord, client: RpcClient, packet: Record<string, unknown>) {
  const source = bridge.captureLiveMessageRuntime(backend, client)
  if (!source) return
  // Capability replacement can resume a background FIFO before any new
  // SessionInfo is read there. The verified runtime's own SDK append
  // attests the session ID; a current prepare/STATE cache can corroborate it.
  const cached = bridge.captureLiveMessageIdentityScope(backend, client, source)
  const start = nativeUserAppendStart(packet, { ...source, sessionId: cached?.sessionId })
  if (!start) return
  const live = backend.liveState ??= new LiveSessionProjection()
  live.record(start, undefined, true)
  const display = live.annotateEvent(start)
  if (!('_pionNativeEntryId' in display.message)
    || display.message._pionNativeEntryId !== start[NATIVE_USER_APPEND_ENTRY]) return // Unadmitted or repeated receipt.
  // Reuse the existing G1 body and refresh path. _pionNativeEntryId is
  // already understood by HistoryLive for both pushes and STATE.
  bridge.win?.webContents.send(EVENT_CHANNEL, {
    ...projectAgentDisplay({ type: 'message_end', message: display.message }, true),
    _pionLive: live.metadata(source.cwd, source.sessionPath)
  })
}

export function attachBackendEvents(bridge: BackendEventsPort, backend: BackendRecord): void {
  const client = backend.client
  ;(bridge.backendEventSources ??= new WeakMap()).set(backend, { client, cwd: backend.cwd })
  client.onEvent((event) => {
    if (backend.client !== client || bridge.backendPool.get(backend.key) !== backend) return
    const capability = backend.capability
    const capabilityEpoch = capability?.epoch
    if (bridge.stopping || backend.historyMutation || backend.historyStopFailed) return
    if (bridge.consumePrivateWidget(backend, event)) return
    const type = (event as { type?: string }).type
    const packet = event as unknown as Record<string, unknown>
    const nativeDisplay = bridge.host?.nativeScopedEvents === true
    if (Object.hasOwn(packet, '_pionSdkUserAppend')) {
      // Only the SDK append creates the user row. The original event owns accounting.
      if (bridge.canPublishNativeScopedEvent(backend, client, capability, capabilityEpoch)) {
        publishUserAppend(bridge, backend, client, packet)
      }
      return
    }
    // Nested billing has private receipts, never independent renderer rows
    // or root lifecycle events. SDK codemode usage covers models.*, not children.
    const parentToolCallId = packet.parentToolCallId
    if (typeof parentToolCallId === 'string' && parentToolCallId.length > 0) {
      bridge.trackBackendEvent(backend, event, type)
      return
    }
    const sdkUserLifecycle = nativeDisplay && packet._pionSdkUserAppendSource === true
      && (type === 'message_start' || type === 'message_end')
      && (packet.message as { role?: string } | undefined)?.role === 'user'
    // Only root persistence/completion notices dirty the ledger. Nested and
    // private UI packets above are never separate billable records.
    if (backend.sessionPath && (type === 'message_end' || type === 'agent_settled'
      || (type === 'entry_appended' && ['usage', 'compaction', 'branch_summary'].includes(
        (event as { entry?: { type?: string } }).entry?.type ?? '')))) {
      bridge.usageLedger?.scheduleSession(backend.sessionPath)
    }
    const liveState = backend.liveState ??= new LiveSessionProjection()
    const source = bridge.captureLiveMessageRuntime(backend, client)
    const cached = source && bridge.captureLiveMessageIdentityScope(backend, client, source)
    const assistantAppend = nativeDisplay && source && packet._pionSdkAssistantAppend
      ? nativeAppendIdentity(packet, { ...source, sessionId: cached?.sessionId }, 'assistant') : undefined
    const displayEvent = event
    // For users only the append creates a row. Assistant finals bind the
    // already streaming row, including when selection has retired the STATE cache.
    if (!sdkUserLifecycle) liveState.record(displayEvent, cached, nativeDisplay, assistantAppend)
    // Observe only admitted root events, after all private/nested consumers.
    bridge.notificationTurns ??= new WeakMap()
    let notificationTurn = bridge.notificationTurns.get(backend)
    if (type === 'agent_start' && (!notificationTurn || notificationTurn.settled || !notificationTurn.owned(backend))) {
      notificationTurn = new SessionNotificationTurn(backend)
      bridge.notificationTurns.set(backend, notificationTurn)
    }
    if (notificationTurn?.owned(backend)) notificationTurn.record(event)
    else bridge.notificationTurns.delete(backend)
    if (type === 'session_info_changed') bridge.invalidateNotificationName(backend)
    if (type === 'agent_start' || type === 'agent_settled'
      || type === 'compaction_start' || type === 'compaction_end') {
      bridge.dispatchLifecycle(backend).generation += 1

    }
    if (type === 'agent_start') {
      if (backend.capability) backend.capability.runPending = true
      backend.queueSettledRunId = undefined
      backend.queueSettledGeneration = undefined
      backend.queueAutoReady = false
    }
    if (type === 'extension_ui_request' && bridge.handleExtensionUiRequest(backend, event)) return

    if (type === 'tool_execution_end' && (event as { toolName?: string }).toolName === ONEIRON_TOOLS.subagents) {
      bridge.clearSubagentPermissions(backend)
    }
    let forwardedEvent = displayEvent
    if (type === 'queue_update') {
      const queue = event as { steering?: unknown; followUp?: unknown }
      const steering = Array.isArray(queue.steering)
        ? queue.steering.filter((message): message is string => typeof message === 'string')
        : []
      const followUp = Array.isArray(queue.followUp)
        ? queue.followUp.filter((message): message is string => typeof message === 'string')
        : []
      backend.rawQueue = { steering, followUp }
      forwardedEvent = { ...displayEvent, ...bridge.projectedQueueSnapshot(backend) }
    }

    // A standalone manual compact has no agent_settled. Automatic compaction
    // stays inside its turn, including when the SDK retries after overflow.
    const manualEnd = type === 'compaction_end' && backend.compacting
      && (event as { reason?: string }).reason === 'manual'
      && !backend.activeRunId && !backend.promptDispatch && !backend.localQueueDispatchPromise
    const backendEffect = applyBackendEvent(
      backend,
      event,
      bridge.desiredModes
    )

    const { runningStateChanged, sessionCompleted } = backendEffect
    // Snapshot before callbacks and telemetry retire the run. Unread is independent
    // of OS notification preferences and local queue suppression.
    const nativeUnread = bridge.host?.nativeScopedEvents === true && type === 'agent_settled'
    const unread = nativeUnread && (backend.completionState === 'completed' || backend.completionState === 'failed')
      ? bridge.captureNativeUnreadCompletion(backend, notificationTurn) : undefined
    if (sessionCompleted) notifySessionCompleted(bridge, backend)
    const settledRunId = type === 'agent_settled' ? backend.activeRunId : undefined
    bridge.trackBackendEvent(backend, event, type)
    if (type === 'agent_settled') {
      settleBackendTurn(bridge, backend, client, capability, capabilityEpoch, settledRunId, nativeUnread, unread)
      bridge.retryKnownCapabilityApplication(backend)
    } else if (type === 'compaction_end') {
      bridge.scheduleCapabilityApplications()
      if (manualEnd && (backend.localFollowUps?.length || backend.controlDispatchPromises?.size)) {
        backend.queueSettledRunId = undefined
        backend.queueSettledGeneration = bridge.dispatchLifecycle(backend).generation
        backend.queueAutoReady = true
        bridge.dispatchNextLocalFollowUp(backend)
      }
    }
    if (runningStateChanged) bridge.pushRunningSessionPaths()
    // Completion means the JSONL is persisted; queue/token events do not.
    // A soft invalidation expires the scan for the next event without repeating IO.
    if (type === 'message_end') bridge.sessionListCache?.invalidate(backend.cwd, { soft: true })
    // Name changes are hard mutations: an old scan must not restore old names.
    if (type === 'session_info_changed') bridge.sessionListCache?.invalidate(backend.cwd)
    if (type === 'agent_start' || type === 'message_start' || type === 'agent_settled'
      || (type === 'message_end' && (!backend.sidebarPublishedSessionPath || backend.sidebarPublishedSessionPath !== backend.sessionPath))) {
      // Keep persisted history fresh even when this backend finishes while a
      // different project or session is selected. A first prompt can also
      // create the session file needed by the sidebar running indicator.
      void bridge.syncBackendSession(backend).catch((error) => {
        console.warn('[oneiron] session publication failed:', error)
      })
    }
    if (sdkUserLifecycle) return
    if (nativeDisplay && (type === 'thinking_level_changed' || type === 'model_changed')) {
      bridge.publishNativeModelMetadataHint(backend, client, capability, capabilityEpoch, liveState,
        type === 'model_changed' ? 'model_change' : 'thinking_level_change')
      return
    }
    // A background event can update its own stream, never the global selection.
    const active = bridge.activeKey === backend.key
    if (!active && !bridge.canPublishNativeScopedEvent(backend, client, capability, capabilityEpoch)) return
    if (active && type === 'agent_start') bridge.setActiveBackendStatus()
    bridge.win?.webContents.send(EVENT_CHANNEL, {
      ...projectAgentDisplay(liveState.annotateEvent(forwardedEvent), nativeDisplay),
      _pionLive: liveState.metadata(backend.cwd, backend.sessionPath)
    })
    if (!active) return
    if (type === 'entry_appended' && (event as { entry?: { customType?: string } }).entry?.customType === 'pion-subagents-state') {
      void bridge.pushSessionInfo()
    }
    if (typeof type === 'string' && STATE_REFRESH_EVENTS.has(type)) {
      void bridge.pushSessionInfo()
      void bridge.refreshSidebarSessions(false)
    }
  })
}

export function attachBackendPipe(bridge: BackendEventsPort, stream: Duplex, backend: BackendRecord, client: RpcClient,
  key: string, cwd: string, bot: Parameters<typeof attachPolicyOwnerPipe>[1]['bot'],
  creation: AgentHostServices['creation']): void {
  backend.startupProcess = (client as unknown as { process: unknown }).process
  if (bridge.policyPipes.has(client)) throw new Error('Agent 策略管道重复')
  const images = bridge.generatedImages.openPipe((header, retired) => {
    const observer = bridge.nativeGeneratedImageObserver
    const tool = backend.nativeToolReceipts?.get(header.toolCallId)
    const runId = backend.activeRunId, backendId = backend.usageBackendId
    const capability = backend.capability, epoch = capability?.epoch
    const path = backend.sessionPath
    const run = runId ? bridge.runStore.get(runId) : undefined
    const win = bridge.win, frame = win?.webContents.mainFrame
    const live = backend.liveState, liveId = live?.backendId
    const sdkRoot = bridge.sdkPaths()
    const runtimeId = header.runtimeId, toolCallId = header.toolCallId
    const generation = bridge.generatedImageRuntimeGenerations?.get(backend)
    if (!observer || !path || !run?.sessionId || run.cwd !== cwd || run.sessionPath !== path || header.cwd !== cwd
      || run.usageBackendId !== backendId || !tool || tool.name !== IMAGE_GENERATION_TOOL_NAME || tool.parentId || tool.rootId !== toolCallId
      || tool.backendId !== backendId || tool.runId !== runId || !backendId || !liveId) throw new Error('Generated image execution unverified')
    const scope = Object.freeze({ cwd, sessionPath: path, sessionId: run.sessionId })
    const check = () => {
      if (retired() || bridge.nativeGeneratedImageObserver !== observer || bridge.host?.nativeScopedEvents !== true
        || !bridge.nativeBackendAvailable(backend) || bridge.backendPool.get(key) !== backend || backend.client !== client
        || backend.usageBackendId !== backendId || backend.liveState !== live || live?.backendId !== liveId
        || bridge.generatedImageRuntimeGenerations?.get(backend) !== generation
        || backend.cwd !== cwd || backend.sessionPath !== path || bridge.sdkRoot !== sdkRoot
        || backend.capability !== capability || capability?.epoch !== epoch
        || (capability && (capability.noticeClient !== client || capability.notice?.runtimeId !== runtimeId || backend.capabilityNoticeEpoch !== epoch))
        || !win || bridge.win !== win || win.isDestroyed?.() || win.webContents.isDestroyed?.()
        || win.webContents.mainFrame !== frame || frame?.detached) throw new Error('Generated image source retired')
    }
    const execution = () => {
      check()
      const currentRun = bridge.runStore.get(tool.runId)
      if (tool.state !== 'running' || backend.activeRunId !== runId || backend.nativeToolReceipts?.get(toolCallId) !== tool
        || !currentRun || currentRun.usageBackendId !== backendId || currentRun.cwd !== cwd
        || currentRun.sessionPath !== path || currentRun.sessionId !== scope.sessionId) {
        throw new Error('Generated image execution retired')
      }
    }
    execution()
    // Close over original source ownership, separately from the short-lived run receipt and byte transfer.
    const source = generatedImageBridgeReceipt(scope, runtimeId, toolCallId, check,
      bridge.captureGeneratedImageBranch(backend, client, scope))
    return { observer, source, scope, execution }
  })
  const pipe = bridge.attachOwnedPolicyPipe(stream, {
    cwd, bot,
    creation: creation && {
      enabled: () => creation.enabled(),
      call: command => {
        // A retained backend may still be working after a tab switch. Use its
        // current SDK binding, including paths allocated after first send.
        const sessionId = bridge.notificationRun(backend)?.sessionId ?? bridge.notificationSessionContext(backend)?.sessionId
        return creation.call({ cwd, sessionPath: backend.sessionPath, sessionId }, command)
      }
    },
    assertCurrent: () => {
      if (!backend || bridge.backendPool.get(key) !== backend || backend.client !== client || backend.historyStopFailed) {
        throw new Error('Agent 策略管道归属已改变')
      }
    },
    authorize: (request, assertPipe) => bridge.authorizeRuntimeExecution(backend, client, request, assertPipe),
    generatedImageConsumer: images.generatedImageConsumer,
    generatedImageBind: images.generatedImageBind,
    onRetire: () => {
      images.retire()
      for (const request of bridge.pendingRequests.getToolPermissionRequests()) {
        const pending = bridge.pendingRequests.getToolPermission(request.id)
        if (pending?.scope?.client === client && bridge.policyPendingScopes.has(request.id)) bridge.clearToolPermissionRequest(request.id)
      }
    }
  })
  bridge.policyPipes.set(client, pipe)
}
