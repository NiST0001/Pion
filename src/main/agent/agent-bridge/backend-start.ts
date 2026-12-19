import { dirname, isAbsolute, join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { Duplex } from 'node:stream'
import { subagentSettingsFilePath } from '../../subagent-settings'
import { questionSettingsFilePath } from '../../question-settings'
import { newBackendCapabilityState } from '../capability-state'
import { DEFAULT_SUBAGENTS_ENABLED } from '../../../shared/subagents'
import { RpcClient, VERSION } from '@earendil-works/pi-coding-agent'
import type { SessionInfo, SessionMeta } from '../../../shared/types'
import { pionRuntimePath } from '../../pi-runtime'
import { ensureNativeTaskExtension } from '../task-planning'
import { ensureNativePlanModeExtension } from '../plan-mode'
import { prepareProcessStart } from '../../process-exit'
import { LiveSessionProjection } from '../live-session-state'
import { restoreSessionModelPreference } from '../session-preferences'
import { SESSIONS_CHANNEL } from '../constants'
import type { BackendPhase, BackendRecord } from '../types'
import { NATIVE_USER_APPEND_ENV } from '../../../host/native/conversation/history-live-evidence'
import type { BridgeRuntime } from './runtime'

// Reviewed with the pinned 1.10.0 adapter: spawn and process assignment precede
// the first await. Only that exact entry can attest a null, never-created child.
const PINNED_RPC_START = RpcClient.prototype.start

type BackendStartPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable'
  | 'assertSessionLoadAllowed' | 'attachBackendEvents' | 'attachBackendPipe' | 'backendArgs'
  | 'backendKeysBySessionPath' | 'backendPool' | 'bindBackendSession' | 'capabilitySettings'
  | 'clearBackendExtensionUiRequests' | 'clearBackendToolPermissionRequests' | 'createBackend'
  | 'getActiveBackend' | 'getProjectTrust' | 'historyRevision' | 'host' | 'hostUserData' | 'listSessions'
  | 'markSubagentBackendGone' | 'movingWorktree' | 'nativeDrafts' | 'nativeStderrSources'
  | 'newSessionKey' | 'observeSubagentProcessExit' | 'policyPipes' | 'processStopClient'
  | 'pushRunCheckpoint' | 'pushRunningSessionPaths' | 'pushSessionInfo' | 'readCapabilityCommands'
  | 'refreshSidebarSessions' | 'restoreQueuedRuns' | 'retainStoppingBackend' | 'runtimeFactory'
  | 'scheduleCapabilityApplications' | 'sdkPaths' | 'sessionModelPreferences'
  | 'sessionSelectionGeneration' | 'setActiveBackendStatus' | 'setStatus' | 'startBackend' | 'status'
  | 'stopHistoryWriter' | 'stopping' | 'subagentSessionStore' | 'toolPermissionStore' | 'updateRunSession'
  | 'usageLedger' | 'win'
>

/** Select a workspace; an individual session backend loads when selected. */
export async function start(bridge: BackendStartPort, cwd: string): Promise<void> {
  bridge.assertHistoryAvailable()
  bridge.sessionSelectionGeneration += 1
  const normalizedCwd = resolve(cwd)
  if (bridge.activeCwd === normalizedCwd && bridge.activeKey) {
    bridge.setActiveBackendStatus()
    await bridge.pushSessionInfo()
    return
  }
  bridge.activeCwd = normalizedCwd
  bridge.activeSessionPath = undefined
  bridge.activeKey = bridge.newSessionKey(normalizedCwd)
  bridge.setStatus({ phase: 'ready', error: undefined, cwd: normalizedCwd })
  bridge.pushRunCheckpoint()
  void bridge.pushSessionInfo()
}

export async function backendArgs(bridge: BackendStartPort, cwd: string, sessionPath?: string): Promise<string[]> {
  const [nativePlanModeExtensionPath, nativeTaskExtensionPath, permissionExtensionPath] = await Promise.all([
    ensureNativePlanModeExtension(bridge.hostUserData()),
    ensureNativeTaskExtension(bridge.hostUserData()),
    bridge.toolPermissionStore.ensureExtension()
  ])
  const trust = bridge.getProjectTrust(cwd)
  if (trust.decision === 'ask') {
    throw new Error('此项目包含本地 Pi 配置或扩展，请先选择是否信任项目')
  }
  return [
    trust.decision === 'trusted' ? '--approve' : '--no-approve',
    '--extension', nativePlanModeExtensionPath,
    '--extension', nativeTaskExtensionPath,
    '--extension', permissionExtensionPath,
    ...(sessionPath ? ['--session', sessionPath] : bridge.host?.nativeScopedEvents ? ['--auto-name'] : [])
  ]
}

export function setActiveBackendStatus(bridge: BackendStartPort): void {
  const backend = bridge.getActiveBackend()
  if (!backend) {
    bridge.setStatus({ phase: 'ready', error: undefined, cwd: bridge.activeCwd })
    return
  }
  bridge.setStatus({
    phase: backend.phase,
    error: backend.phase === 'error' ? bridge.status.error : backend.capability?.error,
    cwd: backend.cwd
  })
}

export async function createBackend(
  bridge: BackendStartPort,
  key: string,
  cwd: string,
  sessionPath?: string,
  assertRequested?: () => void,
  savedNativeResume = false
): Promise<BackendRecord> {
  const assertStartOwnership = () => {
    assertRequested?.()
    bridge.assertSessionLoadAllowed(sessionPath)
    if ([...bridge.backendPool.values()].some(backend =>
      backend.key === key || (sessionPath && backend.sessionPath === sessionPath))) {
      throw new Error('所属会话或项目仍有 Agent writer 保留，未新建替代后端')
    }
  }
  assertStartOwnership()
  const cliPath = bridge.runtimeFactory?.cliPath() ?? pionRuntimePath()
  const args = await bridge.backendArgs(cwd, sessionPath)
  // Read failure must reject BEFORE spawning, never silently use default switches.
  const capabilityStore = bridge.capabilitySettings
  const capabilityPreferences = await capabilityStore?.get()
  bridge.assertHistoryAvailable()
  assertStartOwnership()
  const subagentViewNonce = randomUUID()
  const questionUiNonce = randomUUID()

  let backend!: BackendRecord
  let client!: RpcClient
  const bots = bridge.host?.bots
  const bot = bots?.botIdForSession(sessionPath ?? '')
  const creation = bridge.host?.creation
  const clientOptions = {
    cliPath,
    cwd,
    args,
    env: { PI_CODING_AGENT_DIR: bridge.sdkPaths().agentDir, PION_BOT_SESSION: bot ? '1' : '0',
      PION_OWNED_PLAN_MODE_EXTENSION: args[args.indexOf('--extension') + 1],
      PION_TOOL_PERMISSION_CONFIG: bridge.toolPermissionStore.filePath,
      PION_SUBAGENT_SETTINGS_FILE: subagentSettingsFilePath(bridge.hostUserData()),
      PION_SUBAGENT_VIEW_NONCE: subagentViewNonce,
      PION_QUESTION_SETTINGS_FILE: questionSettingsFilePath(bridge.hostUserData()),
      PION_QUESTION_UI_NONCE: questionUiNonce,
      [NATIVE_USER_APPEND_ENV]: bridge.host?.nativeScopedEvents === true ? '1' : '0',
      ...(bridge.runtimeFactory ? { PION_POLICY_OWNER_REQUIRED: '1', PION_POLICY_CLIENT_ENTRY: join(dirname(cliPath), 'policy-client.mjs') } : {}),
      ...(capabilityStore ? { PION_CAPABILITY_SETTINGS_FILE: capabilityStore.filePath } : {}) },
    ...(bridge.runtimeFactory ? { onHostPipe: (stream: Duplex) =>
      bridge.attachBackendPipe(stream, backend, client, key, cwd, bots?.channel(sessionPath, stream), creation) } : {})
  }
  client = bridge.runtimeFactory ? bridge.runtimeFactory.createClient(clientOptions) : new RpcClient(clientOptions)
  backend = {
    key,
    cwd,
    sessionPath,
    client,
    ...(capabilityPreferences ? { capability: { ...newBackendCapabilityState(capabilityPreferences.revision),
      planCommandPath: args[args.indexOf('--extension') + 1] } } : {}),
    liveState: new LiveSessionProjection(),
    subagentViewNonce,
    questionUiNonce,

    phase: 'starting' as BackendPhase,
    busy: false,
    compacting: false,
    pendingRunIds: [],
    localFollowUps: [],
    directSteering: [],
    subagentsEnabled: DEFAULT_SUBAGENTS_ENABLED,
    companionRunIds: [],
    rawQueue: { steering: [], followUp: [] },
    startPromise: Promise.resolve()
  }
  bridge.backendPool.add(backend)
  if (sessionPath) bridge.backendKeysBySessionPath.set(resolve(sessionPath), key)
  bridge.attachBackendEvents(backend)
  if (bridge.activeKey === key) bridge.setActiveBackendStatus()

  const assertInitializationOwned = () => {
    if (bridge.stopping || bridge.backendPool.get(key) !== backend || backend.client !== client
      || backend.cwd !== cwd || backend.historyStopFailed) throw new Error('Agent 初始化所属后端已改变')
  }
  let startSucceeded = false
  let noProcessCreated = false
  const startPromise = Promise.resolve().then(() => {
    if (assertRequested) {
      // Admission can retire between pool reservation and the spawn microtask.
      noProcessCreated = true
      assertRequested()
      noProcessCreated = false
    }
    const ownsHandle = Object.prototype.hasOwnProperty.call(client, 'process')
    const nativeStart = VERSION === '1.10.0' && client.start === PINNED_RPC_START
    const before = ownsHandle ? (client as unknown as { process: unknown }).process : undefined
    prepareProcessStart(bridge.processStopClient(backend))
    try { return client.start() }
    finally {
      backend.startupProcess = Object.prototype.hasOwnProperty.call(client, 'process')
        ? (client as unknown as { process: unknown }).process : undefined
      noProcessCreated = nativeStart && before === null && backend.startupProcess === null
    }
  }).then(async () => {
      startSucceeded = true
      assertInitializationOwned()
      if (bridge.runtimeFactory) {
        const pipe = bridge.policyPipes.get(client)
        if (!pipe) throw new Error('Agent 策略管道缺失')
        await pipe.ready
        assertInitializationOwned()
      }
      bridge.observeSubagentProcessExit(backend)
      // RpcClient.start() only waits 100 ms. The permission and plan
      // extensions can make cold startup longer, so require one successful
      // RPC round trip before exposing this backend as ready.
      const initialState = await client.getState()
      assertInitializationOwned()
      if (initialState.sessionFile && isAbsolute(initialState.sessionFile) && resolve(initialState.sessionFile) === initialState.sessionFile) {
        backend.sessionPath = initialState.sessionFile
        bridge.backendKeysBySessionPath.set(initialState.sessionFile, key)
        if (!sessionPath && bridge.activeKey === key) bridge.activeSessionPath = initialState.sessionFile
      }
      if (sessionPath && initialState.sessionFile !== sessionPath) throw new Error('Agent 初始化返回的会话路径与请求归属不匹配')
      if (!bot) await restoreSessionModelPreference(client, initialState, sessionPath, bridge.sessionModelPreferences)
      assertInitializationOwned()
      if (backend.capability) {
        const policy = backend.capability
        const latest = await capabilityStore!.get()
        assertInitializationOwned()
        policy.requestedRevision = latest.revision
        try {
          await bridge.readCapabilityCommands(backend)
          if (!policy.notice || policy.notice.revision > latest.revision) throw new Error('能力运行时初始回执未确认')
          policy.appliedRevision = policy.notice.revision
          policy.state = policy.appliedRevision === latest.revision ? 'applied' : 'pending'
        } catch {
          policy.state = 'failed'
        }
      }
      assertInitializationOwned()
      if (bridge.host?.nativeScopedEvents === true && initialState.sessionFile === backend.sessionPath
        && initialState.sessionId && backend.startupProcess) {
        (bridge.nativeStderrSources ??= new WeakMap()).set(backend, {
          client, process: backend.startupProcess, path: initialState.sessionFile, id: initialState.sessionId
        })
      }
      backend.startupProcess = undefined
      backend.phase = 'running'
      console.log('[oneiron] agent subprocess running, session:', sessionPath ?? key)
      if (bridge.activeKey === key) bridge.setActiveBackendStatus()
      void bridge.pushSessionInfo()
      // The exact saved route was verified before native resume. Warming its
      // runtime alone does not change discovery; real persistence events do.
      if (!savedNativeResume) void bridge.refreshSidebarSessions(false)
    })
    .catch(async (error: unknown) => {
      backend.phase = 'error'
      backend.historyStopFailed = true
      bridge.markSubagentBackendGone(backend, false)
      bridge.clearBackendToolPermissionRequests(key)
      bridge.clearBackendExtensionUiRequests(key)
      try {
        // The SDK may clear its handle during stop. Keep the child captured
        // at invocation, including after a rejected start or a late timeout.
        const didNotSpawn = bridge.runtimeFactory?.didNotSpawn?.(client) === true
        await bridge.stopHistoryWriter(backend, startSucceeded || !(noProcessCreated || didNotSpawn))
      } catch {
        bridge.retainStoppingBackend(backend)
      }
      bridge.pushRunningSessionPaths()
      if (bridge.activeKey === key) {
        const message = error instanceof Error ? error.message : String(error)
        bridge.setStatus({ phase: 'error', error: message, cwd })
      }
      throw error
    })
  backend.startPromise = startPromise
  await startPromise
  bridge.scheduleCapabilityApplications()
  return backend
}

export function startBackend(
  bridge: BackendStartPort,
  key: string,
  cwd: string,
  sessionPath?: string,
  assertRequested?: () => void,
  savedNativeResume = false
): Promise<BackendRecord> {
  bridge.assertHistoryAvailable()
  if (bridge.movingWorktree(resolve(cwd))) throw new Error('工作树正在变更')
  const started = bridge.backendPool.start(
    key,
    () => {
      bridge.assertHistoryAvailable()
      return bridge.createBackend(key, cwd, sessionPath, assertRequested, savedNativeResume)
    },
    cwd
  )
  void started.then(() => bridge.scheduleCapabilityApplications(), () => bridge.scheduleCapabilityApplications())
  return started
}

export async function waitForActiveBackend(bridge: BackendStartPort): Promise<BackendRecord | null> {
  const key = bridge.activeKey
  if (!key) return null
  const backend = bridge.backendPool.get(key)
  try {
    if (backend) {
      await backend.startPromise
      return bridge.activeKey === key ? backend : null
    }
    const pending = bridge.backendPool.getStart(key)
    if (!pending) return null
    await pending
    return bridge.activeKey === key ? bridge.backendPool.get(key) ?? null : null
  } catch {
    return null
  }
}

export async function ensureActiveBackend(bridge: BackendStartPort, assertRequested?: () => void, savedNativeResume = false): Promise<BackendRecord> {
  assertRequested?.()
  bridge.assertHistoryAvailable()
  const cwd = bridge.activeCwd ?? bridge.status.cwd
  if (!cwd) throw new Error('没有活动工作目录')
  if (!bridge.activeKey) {
    bridge.activeCwd = resolve(cwd)
    bridge.activeKey = bridge.newSessionKey(bridge.activeCwd)
  }
  const activeCwd = bridge.activeCwd ?? resolve(cwd)
  bridge.activeCwd = activeCwd
  let backend = bridge.backendPool.get(bridge.activeKey)
  if (!backend) {
    const key = bridge.activeKey
    const inFlight = bridge.backendPool.getStart(key)
    if (inFlight) {
      backend = await inFlight
    } else {
      bridge.setStatus({ phase: 'starting', error: undefined, cwd: activeCwd })
      const start = bridge.startBackend(key, activeCwd, bridge.activeSessionPath, assertRequested, savedNativeResume)
      backend = await start
    }
  } else {
    await backend.startPromise
    // A rejected reuse must leave the pending close's status receipt intact.
    if (!backend.historyStopFailed && bridge.activeKey === backend.key) bridge.setActiveBackendStatus()
  }
  bridge.assertHistoryAvailable()
  if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Oneiron 后再使用此会话')
  return backend
}

export async function syncBackendSession(bridge: BackendStartPort, backend: BackendRecord): Promise<void> {
  if (backend.historyMutation || backend.historyStopFailed || backend.capability?.applyPromise) return
  const revision = bridge.historyRevision
  const client = backend.client
  const state = await client.getState().catch(() => null)
  if (backend.client !== client || revision !== bridge.historyRevision || backend.historyMutation || backend.historyStopFailed
    || backend.capability?.applyPromise || bridge.backendPool.get(backend.key) !== backend) return
  if (!state?.sessionFile) return
  const normalizedPath = resolve(state.sessionFile)
  bridge.bindBackendSession(backend, normalizedPath, state)
  if (backend.sidebarPublishedSessionPath !== normalizedPath) {
    let sessions: SessionMeta[]
    try {
      sessions = await bridge.listSessions(backend.cwd)
    } catch (error) {
      // Discovery is a secondary projection: an SDK append can invalidate its
      // snapshot after prompt acceptance. Keep the last published rows and
      // retry only on a later event, without changing the dispatch receipt.
      console.warn('[oneiron] session publication failed:', error)
      return
    }
    // Pi can allocate a path before it writes the JSONL. Retry on subsequent
    // message events until listSessions actually sees the persisted session.
    if (revision === bridge.historyRevision && bridge.backendPool.get(backend.key) === backend
      && !backend.historyMutation && !backend.historyStopFailed
      && backend.sessionPath === normalizedPath && sessions.some((session) => resolve(session.path) === normalizedPath)) {
      backend.sidebarPublishedSessionPath = normalizedPath
      bridge.win?.webContents.send(SESSIONS_CHANNEL, sessions)
    }
  }
}

export function bindBackendSession(
  bridge: BackendStartPort,
  backend: BackendRecord,
  path: string,
  state: Pick<SessionInfo, 'sessionId' | 'messageCount'>
): void {
  backend.sessionPath = path
  if (state.messageCount > 0) bridge.usageLedger?.scheduleSession(path)
  // A draft's allocated path can still change before first dispatch.
  if (backend.liveState && !bridge.nativeDrafts?.has(backend.key)) bridge.subagentSessionStore?.bindParent(backend.liveState.backendId, path)
  bridge.updateRunSession(backend, path, state.sessionId)
  // History reopens only on a changed source signature or explicit mutation.
  bridge.backendKeysBySessionPath.set(path, backend.key)
  if (bridge.activeKey === backend.key) bridge.activeSessionPath = path
  bridge.pushRunningSessionPaths()
  bridge.restoreQueuedRuns(backend)
}
