import { isAbsolute, resolve } from 'node:path'
import { IPC_EVENTS } from '../../../shared/ipc'
import type { McpStatusSnapshot, McpStatusTarget } from '../../../shared/mcp'
import type { AgentStatus, ModelProviderAuthState, ToolPermissionRequest } from '../../../shared/types'
import type { RunOperation, RunTelemetryQuery, RunTelemetryUpdate } from '../../../shared/operations'
import { SessionNotificationTurn } from '../session-notification'
import type { NotificationSessionContext, SessionCompletionNotice } from '../../system-notifications'
import { mcpBackendScope, projectMcpStatusTarget, readCachedMcpStatus, unknownMcpStatus, waitingMcpStatus } from '../mcp-status-bridge'
import {
  CHECKPOINT_CHANNEL, EXTENSION_UI_CHANNEL, MODEL_PROVIDER_AUTH_CHANNEL, RUNNING_SESSIONS_CHANNEL,
  RUN_TELEMETRY_CHANNEL, STATUS_CHANNEL, TOOL_PERMISSION_CHANNEL, UNREAD_SESSIONS_CHANNEL
} from '../constants'
import type { BackendRecord, RunCompletedListener, SessionCompletedListener, ToolPermissionRequestedListener } from '../types'
import type { BridgeRuntime } from './runtime'

type NotificationsPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'backendPool' | 'getActiveBackend' | 'getMcpStatus'
  | 'getPendingExtensionUiRequests' | 'getPendingToolPermissionRequests' | 'getRunningSessionPaths'
  | 'getUnreadSessionPaths' | 'historyRevision' | 'host' | 'metricSample' | 'nativeMetrics'
  | 'nativeStderrSources' | 'notificationNameEpochs' | 'notificationRun' | 'notificationSessionContext'
  | 'notificationTurns' | 'pendingRequests' | 'pendingScopeOwned' | 'pendingTelemetryPushes'
  | 'providerAuthUi' | 'runCompletedListeners' | 'runStore' | 'sessionCompletedListeners'
  | 'sessionInfoScopeOwned' | 'sessionInfoSnapshots' | 'status' | 'stopping' | 'telemetryPushTimer'
  | 'toolPermissionRequestedListeners' | 'unreadSessionPaths' | 'win'
>

/** Main-owned cache only: never initialize a backend or ask the SDK for state. */
export function getMcpStatus(bridge: NotificationsPort, target: McpStatusTarget = {}, ownerId: number): McpStatusSnapshot {
  const win = bridge.win
  if (!win || win.webContents.id !== ownerId) throw new Error('只允许所属主窗口读取 MCP 状态')
  const request = projectMcpStatusTarget(target)
  if (!request) return unknownMcpStatus('scope-mismatch')
  const key = bridge.activeKey
  const cwd = bridge.activeCwd
  const sessionPath = bridge.activeSessionPath
  // Capture only the selected record; target fields must not index the pool.
  const backend = key ? bridge.backendPool.get(key) : undefined
  const backendId = backend?.liveState?.backendId
  if ((request.cwd !== undefined && request.cwd !== cwd)
    || (request.sessionPath !== undefined && request.sessionPath !== sessionPath)
    || (request.backendId !== undefined && backend && request.backendId !== backendId)) {
    return unknownMcpStatus('scope-mismatch', request)
  }
  const selectedScope: McpStatusTarget = {
    ...(cwd !== undefined ? { cwd } : {}), ...(sessionPath !== undefined ? { sessionPath } : {})
  }
  if (!backend) return unknownMcpStatus(bridge.stopping ? 'backend-stopped' : 'no-backend', selectedScope)
  if (backend.key !== key || backend.cwd !== cwd || backend.sessionPath !== sessionPath) {
    return unknownMcpStatus('scope-mismatch', request)
  }
  const scope = mcpBackendScope(backend)
  const cache = backend.mcpStatus?.snapshot
  if (bridge.stopping || backend.historyMutation || backend.historyStopFailed
    || backend.phase === 'error') {
    return unknownMcpStatus('backend-stopped', scope, cache?.revision, cache?.receivedAt)
  }
  if (backend.phase !== 'running' || backend.capability?.applyPromise) return waitingMcpStatus(scope, cache?.revision, cache?.receivedAt)
  return readCachedMcpStatus(backend)
}

export function pushMcpStatus(bridge: NotificationsPort, backend: BackendRecord): void {
  const win = bridge.win
  if (!win || bridge.stopping || backend.historyMutation || backend.historyStopFailed
    || backend.phase !== 'running' || bridge.activeKey !== backend.key
    || bridge.activeCwd !== backend.cwd || bridge.activeSessionPath !== backend.sessionPath
    || bridge.backendPool.get(backend.key) !== backend) return
  win.webContents.send(IPC_EVENTS.AgentMcpStatus, bridge.getMcpStatus(mcpBackendScope(backend), win.webContents.id))
}

export function getRunningSessionPaths(bridge: NotificationsPort): string[] {
  return [...new Set(
    [...bridge.backendPool.values()]
      .filter((backend) => (backend.busy || backend.runCompletionPromise || backend.controlDispatchPromises?.size) && backend.sessionPath)
      .map((backend) => resolve(backend.sessionPath as string))
  )]
}

export function getUnreadSessionPaths(bridge: NotificationsPort): string[] {
  return [...bridge.unreadSessionPaths.keys()]
}

export function getRunTelemetry(bridge: NotificationsPort, query: RunTelemetryQuery = {}): RunOperation[] {
  return bridge.runStore.list(query)
}

export function nativeMetrics(bridge: NotificationsPort, backend: BackendRecord, sessionId: string) {
  const path = backend.sessionPath
  const id = backend.liveState?.backendId
  if (!path || !id || !sessionId) return
  const stats = bridge.runStore.metrics(backend.cwd, path, sessionId, backend.usageBackendId)
  return stats && { ...stats, sample: ++bridge.metricSample, backendId: id, cwd: backend.cwd, sessionPath: path, sessionId }
}

export function activeNativeMetrics(bridge: NotificationsPort) {
  const backend = bridge.getActiveBackend()
  const info = backend && bridge.sessionInfoSnapshots?.get(backend)
  if (backend && info && bridge.sessionInfoScopeOwned(backend, info) && info.sessionPath === backend.sessionPath)
    return bridge.nativeMetrics(backend, info.info.sessionId)
}

export function scheduleRunTelemetry(bridge: NotificationsPort, run?: RunOperation): void {
  if (run) bridge.pendingTelemetryPushes.set(run.id, run)
  if (bridge.telemetryPushTimer) return
  bridge.telemetryPushTimer = setTimeout(() => {
    bridge.telemetryPushTimer = null
    if (bridge.host?.nativeScopedEvents === true) {
      bridge.win?.webContents.send(RUN_TELEMETRY_CHANNEL)
      return
    }
    const update: RunTelemetryUpdate = { runs: [...bridge.pendingTelemetryPushes.values()] }
    bridge.pendingTelemetryPushes.clear()
    bridge.win?.webContents.send(RUN_TELEMETRY_CHANNEL, update)
  }, 160)
}

export function pushRunningSessionPaths(bridge: NotificationsPort): void {
  bridge.win?.webContents.send(RUNNING_SESSIONS_CHANNEL, bridge.getRunningSessionPaths())
}

export function onSessionCompleted(bridge: NotificationsPort, listener: SessionCompletedListener): () => void {
  bridge.sessionCompletedListeners.add(listener)
  return () => bridge.sessionCompletedListeners.delete(listener)
}

export function onToolPermissionRequested(bridge: NotificationsPort, listener: ToolPermissionRequestedListener): () => void {
  bridge.toolPermissionRequestedListeners.add(listener)
  return () => bridge.toolPermissionRequestedListeners.delete(listener)
}

export function notificationSessionContext(bridge: NotificationsPort, backend: BackendRecord): NotificationSessionContext | undefined {
  const cached = bridge.sessionInfoSnapshots?.get(backend)
  if (!cached || !bridge.sessionInfoScopeOwned(backend, cached) || cached.revision !== bridge.historyRevision
    || cached.sessionPath !== backend.sessionPath || cached.info.sessionFile !== backend.sessionPath
    || backend.capability?.applyPromise || !cached.info.sessionId) return undefined
  const nameEpoch = bridge.notificationNameEpochs?.get(backend)
  return { sessionId: cached.info.sessionId,
    ...(cached.notificationNameEpoch === nameEpoch && !nameEpoch?.pending && cached.info.sessionName
      ? { sessionName: cached.info.sessionName } : {}) }
}

export function invalidateNotificationName(bridge: NotificationsPort, backend: BackendRecord, pending = false): void {
  ;(bridge.notificationNameEpochs ??= new WeakMap()).set(backend, { pending })
}

export function notificationRun(bridge: NotificationsPort, backend: BackendRecord, sessionId?: string): RunOperation | undefined {
  const run = backend.activeRunId ? bridge.runStore.get(backend.activeRunId) : undefined
  if (!run || run.id !== backend.activeRunId || !backend.usageBackendId || run.usageBackendId !== backend.usageBackendId
    || !['dispatching', 'running', 'ending'].includes(run.state)
    || run.cwd !== backend.cwd || run.sessionPath !== backend.sessionPath
    || (sessionId && run.sessionId !== sessionId)) return undefined
  return run
}

export function sessionCompletionNotice(bridge: NotificationsPort, backend: BackendRecord): SessionCompletionNotice {
  const context = bridge.notificationSessionContext(backend)
  const notice: SessionCompletionNotice = { cwd: backend.cwd, sessionPath: backend.sessionPath, ...context }
  const run = bridge.notificationRun(backend, context?.sessionId)
  if (!run) return notice
  notice.sessionId ??= run.sessionId
  notice.summary = bridge.notificationTurns?.get(backend)?.summary(backend)
  const now = Date.now()
  if (typeof run.agentStartedAt === 'number' && Number.isFinite(run.agentStartedAt) && run.agentStartedAt > 0) {
    if (now >= run.agentStartedAt) notice.durationMs = now - run.agentStartedAt
    notice.toolCount = run.tools.length
  }
  return notice
}

export function captureNativeUnreadCompletion(bridge: NotificationsPort, backend: BackendRecord, turn?: SessionNotificationTurn) {
  const { cwd, sessionPath, client } = backend
  if (!sessionPath || !isAbsolute(sessionPath) || !isAbsolute(cwd) || cwd.includes('\0') || sessionPath.includes('\0')) return
  const run = bridge.notificationRun(backend)
  if (!run) return
  const context = bridge.notificationSessionContext(backend)
  const sdkIdentity = bridge.nativeStderrSources?.get(backend)
  const knownId = context?.sessionId ?? (sdkIdentity?.client === client && sdkIdentity.path === sessionPath ? sdkIdentity.id : undefined)
  if (knownId && run.sessionId && knownId !== run.sessionId) return
  const text = run.sessionId && backend.completionState === 'completed' && turn?.settled ? turn.summary(backend) : undefined
  return { cwd, sessionPath, runId: run.id, sessionId: run.sessionId ?? knownId, title: context?.sessionName,
    completionPreview: text ? { runId: run.id, text } : undefined }
}

/** Native helper dispatch retains the original pending object, never a UI ID alone. */
export function assertNativeNotificationRequest(bridge: NotificationsPort, request: ToolPermissionRequest, context: NotificationSessionContext): void {
  const pending = bridge.pendingRequests.getToolPermission(request.id)
  const backend = pending?.scope?.backend
  if (pending?.request !== request || !backend || pending.backendKey !== backend.key
    || !bridge.pendingScopeOwned(pending.scope, backend) || (request.timeoutAt !== null && request.timeoutAt <= Date.now())
    || context.origin?.cwd !== backend.cwd || context.origin?.sessionPath !== backend.sessionPath
    || (context.sessionName && context.sessionName !== bridge.notificationSessionContext(backend)?.sessionName)
    || (context.sessionId && context.sessionId !== bridge.notificationSessionContext(backend)?.sessionId)) {
    throw new Error('Native notification request retired')
  }
}

export function notifyToolPermissionRequested(bridge: NotificationsPort, request: ToolPermissionRequest): void {
  const pending = bridge.pendingRequests.getToolPermission(request.id)
  const backend = pending?.scope?.backend
  const context = pending?.request === request && backend && pending.backendKey === backend.key
    && bridge.pendingScopeOwned(pending.scope, backend) ? {
      ...bridge.notificationSessionContext(backend), origin: { cwd: backend.cwd, sessionPath: backend.sessionPath }
    } : undefined
  for (const listener of bridge.toolPermissionRequestedListeners) {
    try {
      listener(request, context)
    } catch (error) {
      console.error('[oneiron] tool permission notification listener failed:', error)
    }
  }
}

export function onRunCompleted(bridge: NotificationsPort, listener: RunCompletedListener): () => void {
  bridge.runCompletedListeners.add(listener)
  return () => bridge.runCompletedListeners.delete(listener)
}

export function setStatus(bridge: NotificationsPort, patch: Partial<AgentStatus>): void {
  bridge.status = { ...bridge.status, ...patch }
  bridge.win?.webContents.send(STATUS_CHANNEL, bridge.status)
}

export function pushRunCheckpoint(bridge: NotificationsPort): void {
  const checkpoint = bridge.getActiveBackend()?.checkpointStatus ?? null
  bridge.win?.webContents.send(CHECKPOINT_CHANNEL, checkpoint)
}

export function pushUnreadSessions(bridge: NotificationsPort): void {
  bridge.win?.webContents.send(UNREAD_SESSIONS_CHANNEL, bridge.host?.nativeScopedEvents === true
    ? { entries: [...bridge.unreadSessionPaths].map(([sessionPath, entry]) => ({ sessionPath, ...entry })) }
    : bridge.getUnreadSessionPaths())
}

export function pushToolPermissionRequests(bridge: NotificationsPort): void {
  bridge.win?.webContents.send(TOOL_PERMISSION_CHANNEL, bridge.getPendingToolPermissionRequests())
}

export function pushExtensionUiRequests(bridge: NotificationsPort): void {
  bridge.win?.webContents.send(EXTENSION_UI_CHANNEL, bridge.getPendingExtensionUiRequests())
}

export function pushModelProviderAuthState(bridge: NotificationsPort): void {
  bridge.win?.webContents.send(MODEL_PROVIDER_AUTH_CHANNEL, bridge.providerAuthUi.getLegacyDisplayState())
}

export function getModelProviderAuthState(bridge: NotificationsPort): ModelProviderAuthState | null {
  return bridge.providerAuthUi.getLegacyDisplayState()
}
