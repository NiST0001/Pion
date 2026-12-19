import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeRuntimeDiagnostics } from '../../../shared/desktop-protocol/native-command-diagnostics'
import { projectRuntimeStderr, unavailableStderr } from '../native-diagnostics'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import type { SessionInfo } from '../../../shared/types'
import type { LiveMessageIdentityScope } from '../live-session-state'
import { projectNativeSessionControls, projectPersistedSessionInfo, projectRuntimeSessionInfo } from './session-info-projection'
import { SESSIONS_CHANNEL, STATE_CHANNEL, TREE_CHANNEL } from '../constants'
import type { BackendRecord, BackendSessionInfoScope } from '../types'
import type { BridgeRuntime } from './runtime'

type SessionInfoPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'backendPool' | 'backendStillOwned'
  | 'captureLiveMessageRuntime' | 'captureSessionInfoScope' | 'desiredModes' | 'dispatchLifecycle'
  | 'effectiveSubagents' | 'existingNativeBackend' | 'getActiveBackend' | 'getSessionInfo' | 'getTree'
  | 'historyRevision' | 'host' | 'hostServicesClosing' | 'listSessions' | 'nativeBackendAvailable'
  | 'nativeMetrics' | 'nativeStderrSources' | 'notificationNameEpochs' | 'openCurrentSessionManager'
  | 'policyPipes' | 'projectedQueueSnapshot' | 'querySessionInfo' | 'readNativeModeFact'
  | 'readPersistedSessionInfo' | 'sessionInfoQueries' | 'sessionInfoScopeOwned' | 'sessionInfoSnapshots'
  | 'sessionListCache' | 'sessionModelPreferences' | 'sessionSelectionGeneration' | 'status' | 'stopping'
  | 'toSessionInfo' | 'win' | 'yoloSessions'
>

/** Explicit in-memory read, with no RPC or fallback to the globally active client. */
export function readNativeRuntimeDiagnostics(bridge: SessionInfoPort, target: NativeConversationTarget): NativeRuntimeDiagnostics {
  const unavailable = (status: NativeRuntimeDiagnostics['status']): NativeRuntimeDiagnostics => ({ status, stderr: unavailableStderr() })
  if (bridge.host?.nativeScopedEvents !== true || bridge.stopping || bridge.hostServicesClosing) return unavailable('unverified')
  if (!target.sessionPath || !target.sessionId) return unavailable('no-runtime')
  const candidates = [...bridge.backendPool.values()].filter(b => b.cwd === target.cwd && b.sessionPath === target.sessionPath)
  if (candidates.length !== 1) return unavailable(candidates.length ? 'unverified' : 'no-runtime')
  const [backend] = candidates
  const source = bridge.nativeStderrSources?.get(backend)
  const client = backend.client
  if (!source || source.client !== client || source.path !== target.sessionPath || source.id !== target.sessionId) {
    return unavailable(backend.phase === 'starting' ? 'starting' : 'unverified')
  }
  if (backend.historyStop?.client === client) return unavailable(backend.historyStopFailed ? 'failed' : 'stopping')
  if (!bridge.nativeBackendAvailable(backend)) return unavailable(backend.phase === 'error' ? 'failed' : 'unverified')
  const process = () => (client as unknown as { process?: unknown }).process
  if (source.process !== process()) return unavailable('unverified')
  const stderr = projectRuntimeStderr(() => client.getStderr())
  if (bridge.nativeStderrSources?.get(backend) !== source || backend.client !== client || source.process !== process()
    || !bridge.nativeBackendAvailable(backend) || backend.sessionPath !== target.sessionPath) return unavailable('unverified')
  return { status: 'running', stderr }
}

/** Native selection/status reads may describe an existing runtime only. */
export async function getNativeConversationState(
  bridge: SessionInfoPort,
  target?: { cwd: string; sessionPath: string | null; sessionId: string | null } | null
): Promise<(SessionInfo & { nativeControls?: ReturnType<typeof projectNativeSessionControls> }) | null> {
  if (target !== undefined) {
    const backend = bridge.existingNativeBackend(target)
    if (!backend || !target) return null
    const scope = bridge.captureSessionInfoScope(backend)
    const win = bridge.win
    const path = backend.sessionPath
    const sessionId = target.sessionId
    const backendId = backend.liveState?.backendId
    const owned = () => bridge.win === win && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.()
      && bridge.nativeBackendAvailable(backend) && bridge.sessionInfoScopeOwned(backend, scope)
      && backend.sessionPath === path && backend.liveState?.backendId === backendId
    if (!owned()) return null
    const info = await bridge.querySessionInfo(backend)
    if (!owned()) return null
    if (!info || info.sessionId !== sessionId || info.sessionFile !== path) {
      throw new Error('Native conversation identity is unverified')
    }
    info.subagentsEnabled = bridge.effectiveSubagents(backend)
    info.yolo = bridge.yoloSessions.has(backend.key)
    return info
  }
  const backend = bridge.getActiveBackend()
  if (!backend || backend.phase !== 'running') return null
  const scope = bridge.captureSessionInfoScope(backend)
  const key = bridge.activeKey
  const cwd = bridge.activeCwd
  const path = bridge.activeSessionPath
  const selection = bridge.sessionSelectionGeneration
  const revision = bridge.historyRevision
  const win = bridge.win
  const owned = () => bridge.win === win && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.()
    && bridge.activeKey === key && bridge.activeCwd === cwd && bridge.activeSessionPath === path
    && bridge.sessionSelectionGeneration === selection && bridge.historyRevision === revision
    && bridge.getActiveBackend() === backend && backend.phase === 'running'
    && bridge.sessionInfoScopeOwned(backend, scope)
    && !backend.capability?.applyPromise
  if (!owned()) return null
  // Await the original existing-client RPC. Errors/unknown remain visible;
  // metadata reads never enter the persisted SDK-open or startup fallback.
  const info = await bridge.querySessionInfo(backend)
  if (!owned()) return null
  if (info) {
    info.subagentsEnabled = bridge.effectiveSubagents(backend)
    info.yolo = key ? bridge.yoloSessions.has(key) : false
  }
  return info
}

export async function getSessionInfo(bridge: SessionInfoPort): Promise<SessionInfo | null> {
  const backend = bridge.getActiveBackend()
  const revision = bridge.historyRevision
  const generation = bridge.sessionSelectionGeneration
  const scope = backend ? bridge.captureSessionInfoScope(backend) : undefined
  const info = await getSessionInfoSnapshot(bridge)
  if (backend !== bridge.getActiveBackend()
    || (backend && scope && !bridge.sessionInfoScopeOwned(backend, scope))
    || revision !== bridge.historyRevision || generation !== bridge.sessionSelectionGeneration) return null
  if (info && backend && (info.liveState?.revision !== backend.liveState?.revision
    || info.liveState?.cwd !== backend.cwd || info.liveState?.sessionPath !== backend.sessionPath)) {
    info.liveState = backend.liveState?.snapshot(backend.cwd, backend.sessionPath)
    // The refreshed replay fence also fences lifecycle flags: never pair new
    // agent_start/settled events with the earlier RPC's busy/compacting state.
    info.isStreaming = backend.busy
    info.isCompacting = backend.compacting
  }
  if (info) {
    info.subagentsEnabled = bridge.effectiveSubagents(backend)
  }
  if (info) info.yolo = bridge.activeKey ? bridge.yoloSessions.has(bridge.activeKey) : false
  return info
}

async function getSessionInfoSnapshot(bridge: SessionInfoPort): Promise<SessionInfo | null> {
  const backend = bridge.getActiveBackend()
  try {
    if (backend?.phase === 'running') return await bridge.toSessionInfo(backend)
    // Do not wait for extension/model initialization to describe persisted history.
    // A fresh session without a real SDK id has no snapshot yet.
    if (!bridge.activeSessionPath) return null
    const info = await bridge.readPersistedSessionInfo(bridge.activeSessionPath)
    return backend ? overlayBackendSessionInfo(bridge, backend, info) : info
  } catch {
    return null
  }
}

export async function readPersistedSessionInfo(bridge: SessionInfoPort, sessionPath: string): Promise<SessionInfo> {
  const manager = await bridge.openCurrentSessionManager(sessionPath)
  const context = manager.buildSessionContext()
  const preference = bridge.sessionModelPreferences?.getSessionModel(sessionPath)
  return projectPersistedSessionInfo(manager, context, preference)
}

function overlayBackendSessionInfo(bridge: SessionInfoPort, backend: BackendRecord, info: SessionInfo): SessionInfo {
  return {
    ...info,
    queuedMessages: bridge.projectedQueueSnapshot(backend),
    isStreaming: backend.busy,
    isCompacting: backend.compacting,
    liveState: backend.liveState?.snapshot(backend.cwd, backend.sessionPath)
  }
}

export function captureLiveMessageRuntime(
  bridge: SessionInfoPort,
  backend: BackendRecord,
  client: RpcClient
): Omit<LiveMessageIdentityScope, 'sessionId'> | undefined {
  const { capability, cwd, sessionPath } = backend
  const notice = capability?.notice
  if (!bridge.backendStillOwned(backend) || backend.client !== client || backend.phase !== 'running'
    || !capability || !sessionPath || !notice?.runtimeId || capability.applyPromise
    || capability.noticeClient !== client || backend.capabilityNoticeEpoch !== capability.epoch
    || notice.cwd !== cwd || notice.sessionPath !== sessionPath) return
  return { cwd, sessionPath, runtimeId: notice.runtimeId }
}

/** Ordinary lifecycle/custom entries still need both positive capability and STATE receipts. */
export function captureLiveMessageIdentityScope(bridge: SessionInfoPort, backend: BackendRecord, client: RpcClient,
  source = bridge.captureLiveMessageRuntime(backend, client)): LiveMessageIdentityScope | undefined {
  const cached = bridge.sessionInfoSnapshots?.get(backend)
  if (!source || !cached || !bridge.sessionInfoScopeOwned(backend, cached)
    || cached.revision !== bridge.historyRevision || cached.identitySelectionGeneration !== bridge.sessionSelectionGeneration
    || cached.identityRuntimeId !== source.runtimeId || cached.sessionPath !== source.sessionPath
    || cached.info.sessionFile !== source.sessionPath || !cached.info.sessionId) return
  return { ...source, sessionId: cached.info.sessionId }
}

export function sessionInfoScopeOwned(bridge: SessionInfoPort, backend: BackendRecord, scope: BackendSessionInfoScope): boolean {
  return !bridge.stopping && bridge.backendPool.get(backend.key) === backend && backend.client === scope.client
    && backend.cwd === scope.cwd && backend.capability === scope.capability && backend.capability?.epoch === scope.capabilityEpoch
}

export async function toSessionInfo(bridge: SessionInfoPort, backend: BackendRecord): Promise<SessionInfo | null> {
  bridge.sessionInfoQueries ??= new WeakMap()
  bridge.sessionInfoSnapshots ??= new WeakMap()
  const scope = bridge.captureSessionInfoScope(backend)
  const cachedInfo = (previousEpoch = false): SessionInfo | null => {
    const cached = bridge.sessionInfoSnapshots?.get(backend)
    return cached && cached.revision === bridge.historyRevision && cached.sessionPath === backend.sessionPath
      && cached.client === scope.client && cached.cwd === scope.cwd && cached.capability === scope.capability
      && (previousEpoch || cached.capabilityEpoch === scope.capabilityEpoch)
      ? overlayBackendSessionInfo(bridge, backend, cached.info) : null
  }
  // The replacement's default model/name is an intermediate state. Do not
  // query/cache it or read an empty allocated path as persisted history.
  if (backend.capability?.applyPromise) return cachedInfo(true)
  let query = bridge.sessionInfoQueries.get(backend)
  if (!query || !bridge.sessionInfoScopeOwned(backend, query)) {
    const previous = query
    const read = () => bridge.sessionInfoScopeOwned(backend, scope)
      && !backend.capability?.applyPromise ? bridge.querySessionInfo(backend) : null
    // Keep the earlier actual RPC in the chain until it settles. A new epoch
    // needs a fresh read, not the old result or a concurrent replacement RPC.
    query = { ...scope, promise: previous ? previous.promise.catch(() => null).then(read) : Promise.resolve(read()) }
    bridge.sessionInfoQueries.set(backend, query)
    const entry = query
    const release = () => {
      if (bridge.sessionInfoQueries?.get(backend) === entry) bridge.sessionInfoQueries.delete(backend)
    }
    // No timer can release this slot: getState still has its own SDK deadline.
    void entry.promise.then(release, release)
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  const timeout = new Promise<null>((resolve) => { timer = setTimeout(() => resolve(null), 2_000) })
  let info: SessionInfo | null
  try {
    info = await Promise.race([query.promise, timeout])
  } catch {
    info = null
  } finally {
    clearTimeout(timer)
  }
  if (!bridge.sessionInfoScopeOwned(backend, scope)) return null
  if (backend.capability?.applyPromise) return cachedInfo(true)
  if (info) return { ...info }
  const cached = cachedInfo()
  if (cached) return cached
  const path = backend.sessionPath
  if (!path) return null
  const persisted = await bridge.readPersistedSessionInfo(path)
  return bridge.sessionInfoScopeOwned(backend, scope) && backend.sessionPath === path
    && !backend.capability?.applyPromise
    ? overlayBackendSessionInfo(bridge, backend, persisted) : null
}

export function readNativeModeFact(bridge: SessionInfoPort, backend: BackendRecord, state: Pick<SessionInfo, 'sessionId' | 'sessionFile'> | undefined) {
  const fact = bridge.policyPipes.get(backend.client)?.readNativeMode()
  if (!fact || !state || fact.cwd !== backend.cwd || fact.sessionPath !== backend.sessionPath
    || fact.sessionPath !== state.sessionFile || fact.sessionId !== state.sessionId) return undefined
  backend.modePrimed = fact.mode
  bridge.desiredModes.set(backend.key, fact.mode)
  return fact.mode
}

function nativeSessionControls(bridge: SessionInfoPort, backend: BackendRecord, state: Awaited<ReturnType<RpcClient['getState']>>) {
  if (bridge.host?.nativeScopedEvents !== true || !bridge.nativeBackendAvailable(backend)
    || state.sessionFile !== backend.sessionPath || !state.sessionId) return undefined
  const mode = bridge.readNativeModeFact(backend, state)
  const active = bridge.getActiveBackend() === backend && bridge.activeCwd === backend.cwd
    && bridge.activeSessionPath === backend.sessionPath
  return { ...projectNativeSessionControls(mode, active, state),
    metrics: bridge.nativeMetrics(backend, state.sessionId), capacity: state.model?.contextWindow }
}

export async function querySessionInfo(bridge: SessionInfoPort, backend: BackendRecord): Promise<SessionInfo | null> {
  const scope = bridge.captureSessionInfoScope(backend)
  const notificationNameEpoch = bridge.notificationNameEpochs?.get(backend)
  const identitySelectionGeneration = bridge.sessionSelectionGeneration
  const identityRuntimeId = backend.capability?.noticeClient === scope.client
    && backend.capabilityNoticeEpoch === scope.capability?.epoch ? scope.capability?.notice?.runtimeId : undefined
  const revision = bridge.historyRevision
  const sessionPath = backend.sessionPath
  const lifecycle = bridge.dispatchLifecycle(backend).generation
  const busy = backend.busy
  const compacting = backend.compacting
  const state = await scope.client.getState()
  // Late results may warm only their exact client/runtime epoch, never an
  // application intermediate or an A → B → A replacement at the same path.
  if (!bridge.sessionInfoScopeOwned(backend, scope) || backend.capability?.applyPromise
    || revision !== bridge.historyRevision || sessionPath !== backend.sessionPath) return null
  const lifecycleChanged = lifecycle !== bridge.dispatchLifecycle(backend).generation
    || busy !== backend.busy || compacting !== backend.compacting
  const info: SessionInfo = {
    ...(bridge.host?.nativeScopedEvents === true ? { nativeControls: nativeSessionControls(bridge, backend, state) } : {}),
    ...projectRuntimeSessionInfo(state, backend.busy, backend.compacting, lifecycleChanged),
    queuedMessages: bridge.projectedQueueSnapshot(backend),
    liveState: backend.liveState?.snapshot(backend.cwd, backend.sessionPath)
  }
  bridge.sessionInfoSnapshots?.set(backend, { ...scope, revision, sessionPath, info, notificationNameEpoch,
    identityRuntimeId, identitySelectionGeneration })
  return info
}

function captureRefresh(bridge: SessionInfoPort) {
  const generation = bridge.sessionSelectionGeneration
  const backend = bridge.getActiveBackend()
  const scope = backend ? bridge.captureSessionInfoScope(backend) : undefined
  const revision = bridge.historyRevision
  const activeKey = bridge.activeKey
  const activeSessionPath = bridge.activeSessionPath
  return () => revision === bridge.historyRevision && generation === bridge.sessionSelectionGeneration
    && bridge.getActiveBackend() === backend && (!backend || !scope || bridge.sessionInfoScopeOwned(backend, scope))
    && bridge.activeKey === activeKey && bridge.activeSessionPath === activeSessionPath
}

export async function pushSessionInfo(bridge: SessionInfoPort): Promise<void> {
  const current = captureRefresh(bridge)
  const info = await bridge.getSessionInfo()
  if (!current()) return
  bridge.win?.webContents.send(STATE_CHANNEL, info)
}

export async function refreshSidebarSessions(bridge: SessionInfoPort, invalidate = true): Promise<void> {
  const cwd = bridge.status.cwd
  if (invalidate && cwd) bridge.sessionListCache?.invalidate(cwd)
  try {
    const sessions = await bridge.listSessions(cwd)
    if (bridge.status.cwd !== cwd) return
    bridge.win?.webContents.send(SESSIONS_CHANNEL, sessions)
  } catch (error) {
    // Retain the renderer's last known rows; a failed scan is not zero sessions.
    console.warn('[oneiron] sidebar session refresh failed:', error)
  }
}

/** Push state + session list + branch tree to the renderer. */
export async function refresh(bridge: SessionInfoPort): Promise<void> {
  const current = captureRefresh(bridge)
  const activeCwd = bridge.activeCwd
  const [info, sessions, tree] = await Promise.all([
    bridge.getSessionInfo(),
    bridge.listSessions(),
    bridge.host?.nativeScopedEvents ? undefined : bridge.getTree()
  ])
  if (!current() || bridge.activeCwd !== activeCwd) return
  bridge.win?.webContents.send(STATE_CHANNEL, info)
  bridge.win?.webContents.send(SESSIONS_CHANNEL, sessions)
  if (tree !== undefined) bridge.win?.webContents.send(TREE_CHANNEL, tree)
}
