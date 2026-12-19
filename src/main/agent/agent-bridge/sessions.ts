import { dirname, resolve } from 'node:path'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import type { SessionMeta } from '../../../shared/types'
import { SessionListCache } from '../session-list-cache'
import { SessionDiscovery } from '../session-discovery'
import { sessionMode } from '../wire'
import { captureHistorySnapshot, matchesListedSession, openCachedSessionManager, type SessionHistorySnapshot } from './session-source'
import type { BridgeRuntime } from './runtime'

type SessionsPort = Pick<BridgeRuntime,
  | 'activateLogicalSession' | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable'
  | 'assertSessionLoadAllowed' | 'backendKeysBySessionPath' | 'branchMemberships' | 'capabilityControl'
  | 'captureSessionBranch' | 'desiredModes' | 'discovery' | 'ensureActiveBackend' | 'getActiveBackend'
  | 'host' | 'hostServicesClosing' | 'invalidateNotificationName' | 'listSidebarMetadata'
  | 'loadSessionList' | 'newSessionInFlight' | 'newSessionKey' | 'openCurrentSessionManager'
  | 'openCurrentSessionSource' | 'openSessionManager' | 'pushQueueSnapshot' | 'pushRunCheckpoint'
  | 'pushSessionInfo' | 'pushUnreadSessions' | 'refreshSidebarSessions' | 'resolveListedSession'
  | 'resolveListedSessionSource' | 'scheduleCapabilityApplications' | 'sdkPaths' | 'selectListedSession'
  | 'sessionBackend' | 'sessionDiscovery' | 'sessionListCache' | 'sessionListRevision'
  | 'sessionManagerSignatures' | 'sessionManagers' | 'sessionSelectionGeneration' | 'sessionSourceStats'
  | 'setActiveBackendStatus' | 'setStatus' | 'status' | 'syncBackendSession' | 'unreadSessionPaths'
  | 'withListedSessionOpen'
>

export async function newSession(bridge: SessionsPort): Promise<void> {
  bridge.assertHistoryAvailable()
  if (bridge.newSessionInFlight) return bridge.newSessionInFlight
  const operation = createNewSession(bridge)
  bridge.newSessionInFlight = operation
  try {
    await operation
  } finally {
    if (bridge.newSessionInFlight === operation) bridge.newSessionInFlight = null
    bridge.scheduleCapabilityApplications()
  }
}

async function createNewSession(bridge: SessionsPort): Promise<void> {

  bridge.sessionSelectionGeneration += 1
  const cwd = bridge.activeCwd ?? bridge.status.cwd
  if (!cwd) throw new Error('没有活动工作目录')

  // A fresh session is already usable once its empty backend exists. Do not
  // create another backend/session when the user clicks "new session" again.
  const existing = bridge.getActiveBackend()
  if (existing) {
    await existing.startPromise
    const currentState = await existing.client.getState().catch(() => null)
    const isEmpty = currentState
      && currentState.messageCount === 0
      && !currentState.isStreaming
      && currentState.pendingMessageCount === 0
    if (isEmpty) {
      await bridge.pushSessionInfo()
      return
    }
    await bridge.syncBackendSession(existing)
  }

  bridge.activeCwd = resolve(cwd)
  bridge.activeSessionPath = undefined
  bridge.activeKey = bridge.newSessionKey(bridge.activeCwd)
  bridge.setStatus({ phase: 'ready', error: undefined, cwd: bridge.activeCwd })
  bridge.pushRunCheckpoint()
  // A fresh session has no backend until its first prompt. Start it here so
  // model/thinking pickers are usable before the first message is sent.
  await bridge.ensureActiveBackend()
  await bridge.pushSessionInfo()
}

export function openSessionManager(bridge: SessionsPort, sessionPath: string): SessionManager {
  return openCachedSessionManager(sessionPath, bridge.sessionManagers, bridge.sessionManagerSignatures)
}

export async function openCurrentSessionManager(bridge: SessionsPort, sessionPath: string, assertSourceCurrent?: () => void): Promise<SessionManager> {
  return (await bridge.openCurrentSessionSource(sessionPath, assertSourceCurrent)).manager
}

export function activateLogicalSession(bridge: SessionsPort, sessionPath: string, cwd?: string, selectedManager?: SessionManager): void {

  const target = resolve(sessionPath)
  bridge.assertSessionLoadAllowed(target)
  bridge.activeSessionPath = target
  bridge.activeKey = bridge.backendKeysBySessionPath.get(target) ?? target
  bridge.activeCwd = resolve(cwd ?? bridge.activeCwd ?? bridge.status.cwd ?? dirname(target))
  try {
    const manager = selectedManager ?? bridge.openSessionManager(target)
    const membership = bridge.captureSessionBranch(target, manager)
    bridge.desiredModes.set(bridge.activeKey, membership.mode ??= sessionMode(membership.branch))
  } catch {
    bridge.desiredModes.set(bridge.activeKey, 'build')
  }
  bridge.setActiveBackendStatus()
  bridge.pushRunCheckpoint()
  const activeBackend = bridge.getActiveBackend()
  if (activeBackend) bridge.pushQueueSnapshot(activeBackend)
}

/** Select a session and load its backend once, reusing it on later visits. */
export async function switchSession(bridge: SessionsPort, sessionPath: string): Promise<{ cancelled: boolean }> {
  const selection = await bridge.selectListedSession(sessionPath)
  if (!selection || selection.generation !== bridge.sessionSelectionGeneration) return { cancelled: true }
  const { target, generation } = selection
  // Activate the logical session synchronously, then warm its backend in the
  // background. The renderer can read the cached SessionManager immediately
  // instead of waiting for a fresh pi subprocess to boot.
  void bridge.ensureActiveBackend()
    .then(async () => {
      if (generation !== bridge.sessionSelectionGeneration || bridge.activeSessionPath !== target) return
      // Selection does not mutate the session index. Avoid rescanning every
      // project while the renderer is mounting a large conversation.
      await bridge.pushSessionInfo()
    })
    .catch(() => {
      // The status event contains the startup error for the active session.
    })
  return { cancelled: false }
}

/** Shared logical switch. Native callers keep their operation slot through
 * startup instead of scheduling the ordinary detached warm-up. */
export async function selectListedSession(bridge: SessionsPort, sessionPath: string, native?: {
  cwd: string; sessionId: string; guard(): void; assertTrusted(): void
}): Promise<{ target: string; generation: number } | undefined> {
  const generation = ++bridge.sessionSelectionGeneration
  const guard = native && (() => {
    native.guard()
    if (generation !== bridge.sessionSelectionGeneration) throw new Error('Native conversation selection changed')
  })
  const { path: target, manager } = await bridge.resolveListedSessionSource(sessionPath, guard)
  guard?.()
  if (generation !== bridge.sessionSelectionGeneration) return
  native?.assertTrusted()
  const cwd = manager.getCwd()
  if (native && !matchesListedSession(manager, cwd, native)) {
    throw new Error('Native conversation history identity changed')
  }
  if (!native && bridge.unreadSessionPaths.delete(target)) bridge.pushUnreadSessions()
  bridge.activateLogicalSession(target, cwd || bridge.activeCwd, manager)
  return { target, generation }
}

export function forgetRemovedSessionSource(bridge: SessionsPort, path: string): void {
  const manager = bridge.sessionManagers.get(path)
  if (manager) bridge.branchMemberships?.delete(manager)
  bridge.sessionManagers.delete(path)
  bridge.sessionManagerSignatures.delete(path)
  // The original stat still settles through its existing waiters and cleanup.
  const pending = bridge.sessionSourceStats?.get(path)
  if (pending) pending.removed = true
}

/** Private Node history seam: the ordinary cached SDK manager owns parsing,
 * migration and branch selection. No runtime/client is started by this read. */
export async function getSessionHistorySnapshot(
  bridge: SessionsPort,
  sessionPath: string,
  assertCurrent?: () => void
): Promise<SessionHistorySnapshot> {
  const assertOpen = () => { if (bridge.hostServicesClosing) throw new Error('Agent 宿主正在关闭') }
  assertOpen()
  const { manager, signature, path } = await bridge.withListedSessionOpen(sessionPath, assertCurrent,
    (path, guard) => bridge.openCurrentSessionSource(path, () => { guard(); assertOpen() }))
  assertCurrent?.()
  assertOpen()
  bridge.assertSessionLoadAllowed(path)
  // A completed deletion may have dropped its removal slot since the stat.
  // Never install history from a parsed manager that lost its cache ownership.
  if (bridge.sessionManagers.get(path) !== manager || bridge.sessionManagerSignatures.get(path) !== signature) {
    throw new Error('会话来源已变化')
  }
  const membership = bridge.captureSessionBranch(path, manager)
  if (membership.history?.signature === signature) return membership.history.snapshot
  const snapshot = captureHistorySnapshot(manager, signature, membership.leafId, () => membership.branch)
  membership.history = { signature, snapshot }
  return snapshot
}

/**
 * Resolve a session path without restricting it to the currently selected
 * project. The backend pool is global, so a session from another project or
 * worktree can be selected and reused as well.
 */
export async function resolveListedSession(bridge: SessionsPort, sessionPath: string, assertCurrent?: () => void): Promise<string> {
  return (await bridge.resolveListedSessionSource(sessionPath, assertCurrent)).path
}

export function resolveListedSessionSource(bridge: SessionsPort, sessionPath: string, assertCurrent?: () => void) {
  return bridge.withListedSessionOpen(sessionPath, assertCurrent, async (path, guard) => ({
    manager: await bridge.openCurrentSessionManager(path, guard)
  }))
}

export async function renameSession(bridge: SessionsPort, name: string, sessionPath?: string, nativeIntent?: {
  source: { cwd: string; sessionId: string }
  assertCurrent(ownControl?: Promise<unknown>): void; beforeMutation(ownControl?: Promise<unknown>): void; committed(): void
}): Promise<void> {
  nativeIntent?.assertCurrent()
  if (nativeIntent && !sessionPath) throw new Error('Explicit native session target required')
  bridge.assertHistoryAvailable()
  if (typeof name !== 'string') throw new Error('会话名称无效')
  const normalizedName = name.replace(/[\r\n]+/g, ' ').trim()
  if (!normalizedName) throw new Error('会话名称不能为空')

  if (!sessionPath) {
    const backend = bridge.getActiveBackend()
    if (!backend) throw new Error('agent 未启动')
    if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Oneiron 后再使用此会话')
    await backend.startPromise
    bridge.assertHistoryAvailable()
    bridge.invalidateNotificationName(backend, true)
    try {
      await bridge.capabilityControl(backend, () => backend.client.setSessionName(normalizedName))
    } finally {
      bridge.invalidateNotificationName(backend)
    }
    await bridge.syncBackendSession(backend)
    await bridge.pushSessionInfo()
    void bridge.refreshSidebarSessions()
    return
  }

  const target = nativeIntent ? resolve(sessionPath) : await bridge.resolveListedSession(sessionPath)
  nativeIntent?.assertCurrent()
  const backend = bridge.sessionBackend(target)
  const source = nativeIntent?.source
  const ownerCwd = source?.cwd ?? bridge.sessionManagers.get(target)?.getCwd() ?? backend?.cwd
  bridge.assertHistoryAvailable()
  if (backend) {
    if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Oneiron 后再使用此会话')
    await backend.startPromise
    nativeIntent?.assertCurrent()
    bridge.assertHistoryAvailable()
    bridge.invalidateNotificationName(backend, true)
    try {
      await bridge.capabilityControl(backend, () => backend.client.setSessionName(normalizedName), undefined, ownControl => {
        nativeIntent?.assertCurrent(ownControl)
        nativeIntent?.beforeMutation(ownControl)
      })
      // Positive SDK completion is independent of later UI publication.
      nativeIntent?.committed()
    } finally {
      bridge.invalidateNotificationName(backend)
    }
    bridge.sessionManagers.delete(target)
    bridge.sessionManagerSignatures.delete(target)
  } else {
    const manager = nativeIntent ? await bridge.openCurrentSessionManager(target, nativeIntent.assertCurrent) : bridge.openSessionManager(target)
    nativeIntent?.assertCurrent()
    if (source && !matchesListedSession(manager, manager.getCwd(), source)) throw new Error('Native session source identity changed')
    nativeIntent?.beforeMutation()
    manager.appendSessionInfo(normalizedName)
    nativeIntent?.committed()
    bridge.sessionManagers.set(target, manager)
    bridge.sessionManagerSignatures.delete(target)
  }

  if (ownerCwd) bridge.sessionListCache?.invalidate(ownerCwd)
  if (bridge.activeSessionPath === target) await bridge.pushSessionInfo()
  void bridge.refreshSidebarSessions()
}

/** Share the verified metadata buckets and actual scans, without admitting the
 * legacy whole-list token reads/push for a paged native sidebar. */
export function discovery(bridge: SessionsPort) {
  return bridge.sessionDiscovery ??= new SessionDiscovery(() => bridge.sdkPaths().agentDir, undefined, undefined,
    cwd => bridge.host?.bots?.sessionDirectory(cwd))
}

export function listSidebarMetadata(bridge: SessionsPort, cwd: string): Promise<SessionMeta[]> {
  return bridge.discovery().list(cwd)
}

export function streamSidebarMetadata(bridge: SessionsPort, cwd: string): AsyncIterable<SessionMeta> {
  return bridge.discovery().stream(cwd)
}

export async function loadSessionList(bridge: SessionsPort, directory: string): Promise<SessionMeta[]> {
  const sessions = await bridge.listSidebarMetadata(directory)
  const sidebarRevision = bridge.sessionListRevision = (bridge.sessionListRevision ?? 0) + 1
  return sessions.map(session => ({ ...session, sidebarRevision }))
}

export async function listSessions(bridge: SessionsPort, cwd?: string): Promise<SessionMeta[]> {
  const dir = cwd ?? bridge.status.cwd
  if (!dir) return []
  // Discovery already collects optional totals in the same metadata scan.
  bridge.sessionListCache ??= new SessionListCache(directory => bridge.loadSessionList(directory))
  return bridge.sessionListCache.list(dir)
}
