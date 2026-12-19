import { SUBAGENT_CAPABILITY_ID } from '../../../shared/capabilities'
import type { NativeP4ModeLease } from '../../../host/native/business/capabilities'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { capabilityEnabled } from '../../../shared/capability-settings'
import { capabilityBackendIdle, capabilityCommandFrom, capabilityNeedsApplication } from '../capability-state'
import { DEFAULT_SUBAGENTS_ENABLED } from '../../../shared/subagents'
import type { AgentMode } from '../../../shared/types'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type ModesPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertDispatchLease' | 'assertHistoryAvailable'
  | 'backendStillOwned' | 'cachedNativeTaskScope' | 'capabilityControl'
  | 'capabilityHasPendingInteraction' | 'capabilitySettings' | 'clearSubagentPermissions'
  | 'clearToolPermissionRequest' | 'desiredModes' | 'dispatchNextLocalFollowUp' | 'effectiveSubagents'
  | 'existingNativeBackend' | 'getActiveBackend' | 'getPendingToolPermissionRequests' | 'getProjectTrust'
  | 'historyRevision' | 'nativeBackendAvailable' | 'pendingRequests' | 'pushSessionInfo'
  | 'readCapabilityCommands' | 'readNativeModeFact' | 'reserveDispatch' | 'respondToExtensionUi'
  | 'scheduleCapabilityApplications' | 'sessionInfoScopeOwned' | 'sessionInfoSnapshots'
  | 'sessionSelectionGeneration' | 'setMode' | 'setSubagentsMode' | 'setYoloMode' | 'win' | 'yoloSessions'
>

export async function setYoloMode(bridge: ModesPort, enabled: boolean, nativeGuard?: { assertCurrent(): void }): Promise<void> {
  nativeGuard?.assertCurrent()

  const key = bridge.activeKey
  if (!key) throw new Error('没有活动会话')
  if (enabled) bridge.yoloSessions.add(key)
  else bridge.yoloSessions.delete(key)
  // Native metadata is memory-only; legacy refresh behavior stays unchanged.
  if (!nativeGuard) void bridge.pushSessionInfo()
}

export function clearSubagentPermissions(bridge: ModesPort, backend: BackendRecord): void {
  for (const request of bridge.getPendingToolPermissionRequests()) {
    const pending = bridge.pendingRequests.getToolPermission(request.id)
    if (!request.subagent || pending?.backendKey !== backend.key) continue
    if (!pending.resolveApproval) bridge.respondToExtensionUi(backend.client, pending.extensionRequestId, { value: 'deny' })
    bridge.clearToolPermissionRequest(request.id)
  }
}

export function effectiveSubagents(bridge: ModesPort, backend?: BackendRecord | null): boolean {
  const global = bridge.capabilitySettings?.getSnapshot()
  return (backend?.subagentsEnabled ?? DEFAULT_SUBAGENTS_ENABLED)
    && (!bridge.capabilitySettings || (!!global && capabilityEnabled(global, SUBAGENT_CAPABILITY_ID, 'subagent')))
    && (!backend?.capability || (backend.capability.noticeClient === backend.client && backend.capability.notice?.subagentsEnabled === true))
}

export async function setSubagentsMode(bridge: ModesPort, enabled: boolean, sessionId: string, ownerId: number, current?: () => void): Promise<void> {
  bridge.assertHistoryAvailable()
  if (bridge.win?.webContents.id !== ownerId) throw new Error('只允许所属主窗口切换子代理')
  if (typeof enabled !== 'boolean' || typeof sessionId !== 'string' || !sessionId) throw new Error('子代理开关参数无效')
  const backend = bridge.getActiveBackend()
  if (!backend) throw new Error('会话尚未就绪')
  if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Oneiron 后再使用此会话')
  if (backend.subagentsModePending) throw new Error('子代理开关正在切换')
  backend.subagentsModePending = true
  try {
    await backend.startPromise
    const client = backend.client
    // The switch belongs to the session, even if a turn starts or settles during the lookup.
    const [state, commands] = await Promise.all([client.getState(), client.getCommands()])
    const selected = () => bridge.backendStillOwned(backend) && backend.client === client && bridge.activeKey === backend.key
    if (!selected() || state.sessionId !== sessionId) throw new Error('会话已切换，请重试')
    if (backend.capability?.applyPromise) throw new Error('能力运行时正在应用')
    if (enabled && bridge.capabilitySettings) {
      const preferences = await bridge.capabilitySettings.get()
      if (!selected()) throw new Error('会话已切换，请重试')
      if (!capabilityEnabled(preferences, SUBAGENT_CAPABILITY_ID, 'subagent')) throw new Error('子代理已在全局能力设置中关闭')
    }
    if (enabled && bridge.desiredModes.get(backend.key) === 'plan') throw new Error('计划模式不启用编码子代理')
    if (bridge.capabilitySettings ? !capabilityCommandFrom(commands, 'pion-subagents', '<inline:pion-subagents>')
      : !commands.some((command) => command.name === 'pion-subagents')) throw new Error('当前运行时不支持已确认来源的内置子代理')
    await bridge.capabilityControl(backend, () => {
      current?.()
      return client.prompt(enabled ? '/pion-subagents on' : '/pion-subagents off')
    })
    if (!bridge.backendStillOwned(backend) || backend.client !== client) return
    backend.subagentsEnabled = enabled
    if (bridge.capabilitySettings) await bridge.readCapabilityCommands(backend).catch(() => undefined)
    if (!enabled) bridge.clearSubagentPermissions(backend)
    if (bridge.activeKey === backend.key) await bridge.pushSessionInfo()
  } finally {
    backend.subagentsModePending = false
    bridge.scheduleCapabilityApplications()
  }
}

export async function setMode(
  bridge: ModesPort,
  mode: AgentMode,
  nativeGuard?: { assertCurrent(): void; assertIdle(ownBusy?: boolean): void; ownsBackend(): boolean }
): Promise<void> {
  nativeGuard?.assertIdle()

  bridge.assertHistoryAvailable()
  const key = bridge.activeKey
  if (!key) throw new Error('没有活动会话')
  const backend = bridge.getActiveBackend()
  if (!backend) {
    bridge.desiredModes.set(key, mode)
    return
  }
  if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Oneiron 后再使用此会话')
  await backend.startPromise
  nativeGuard?.assertIdle()
  const lease = bridge.reserveDispatch(backend)
  const currentState = await backend.client.getState().catch(error => { if (nativeGuard) throw error; return null })
  nativeGuard?.assertIdle()
  bridge.assertDispatchLease(lease)
  bridge.assertHistoryAvailable()
  if (nativeGuard && (!currentState || currentState.sessionFile !== backend.sessionPath
    || currentState.sessionId !== bridge.sessionInfoSnapshots?.get(backend)?.info.sessionId
    || currentState.pendingMessageCount)) throw new Error('Native mode state unverified')
  if (
    backend.busy
    || backend.compacting
    || backend.localQueueDispatching
    || backend.runCompletionPromise
    || (backend.localFollowUps?.length ?? 0) > 0
    || currentState?.isStreaming
    || currentState?.isCompacting
  ) {
    throw new Error('当前会话正在运行，请等待完成或中止后再切换工作模式')
  }
  backend.busy = true
  try {
    nativeGuard?.assertCurrent()
    const commands = await backend.client.getCommands()
    nativeGuard?.assertIdle(true)
    bridge.assertDispatchLease(lease)
    if (nativeGuard && !backend.capability?.planCommandPath) throw new Error('Native plan source unverified')
    if (backend.capability ? !backend.capability.planCommandPath || !capabilityCommandFrom(commands, 'plan', backend.capability.planCommandPath)
      : !commands.some((command) => command.name === 'plan')) {
      throw new Error('Oneiron 计划模式未加载')
    }
    await bridge.capabilityControl(backend, () => backend.client.prompt(mode === 'plan' ? '/plan start' : '/plan exit'),
      undefined, nativeGuard ? () => {
        nativeGuard.assertCurrent()
        bridge.assertDispatchLease(lease)
      } : undefined)
    // A successful command is a backend fact even after the UI intent retires.
    // Never write it onto a replacement runtime or a different branch.
    if (nativeGuard) {
      if (nativeGuard.ownsBackend() && lease.ownsReservation()) {
        bridge.desiredModes.set(key, mode)
        backend.modePrimed = mode
      }
      nativeGuard.assertCurrent()
    } else {
      bridge.assertDispatchLease(lease)
      bridge.desiredModes.set(key, mode)
      backend.modePrimed = mode
    }
  } finally {
    // A command can launch independent extension work. Its events own busy,
    // even if the command's own disposition is handled.
    if (lease.owns()) {
      backend.busy = false
    }
    if (bridge.backendStillOwned(backend) && !backend.busy && !backend.compacting && !backend.localQueueDispatching && backend.queueAutoReady === true && !backend.runCompletionPromise && (backend.localFollowUps?.length ?? 0) > 0) {
      bridge.dispatchNextLocalFollowUp(backend)
    }
  }
}

/** Pure-memory metadata over an exact existing backend. No ensure/start path. */
export function captureNativeModeControl(
  bridge: ModesPort,
  target: NativeConversationTarget,
  assertCurrent: () => void,
  expectedBackendId?: string
): NativeP4ModeLease | null {
  const scope = bridge.cachedNativeTaskScope(target, assertCurrent)
  if (!scope || (expectedBackendId !== undefined && scope.backendId !== expectedBackendId)) return null
  const backend = bridge.existingNativeBackend(target)!
  const client = backend.client, win = bridge.win, frame = win?.webContents.mainFrame
  const capability = backend.capability, epoch = capability?.epoch
  const cwd = backend.cwd, path = backend.sessionPath, backendId = scope.backendId, sessionId = target.sessionId
  const selection = bridge.sessionSelectionGeneration
  const trust = JSON.stringify(bridge.getProjectTrust(cwd))
  const ownsBackend = () => bridge.nativeBackendAvailable(backend) && backend.client === client
    && backend.cwd === cwd && backend.sessionPath === path && backend.liveState?.backendId === backendId
    && backend.capability === capability && capability?.epoch === epoch
  const check = () => {
    assertCurrent()
    const cached = bridge.sessionInfoSnapshots?.get(backend)
    if (!ownsBackend() || !win || bridge.win !== win || win.isDestroyed?.() || win.webContents.isDestroyed?.()
      || win.webContents.mainFrame !== frame || frame?.detached
      || !cached || !bridge.sessionInfoScopeOwned(backend, cached) || cached.info.sessionId !== sessionId
      || cached.info.sessionFile !== path || cached.revision !== bridge.historyRevision
      || JSON.stringify(bridge.getProjectTrust(cwd)) !== trust) throw new Error('Native mode target retired')
  }
  const active = () => bridge.getActiveBackend() === backend && bridge.activeCwd === cwd && bridge.activeSessionPath === path
  let pending: Promise<void> | undefined
  const controls = backend.controlDispatchPromises ??= new Set()
  const assertActive = () => {
    check(); bridge.assertHistoryAvailable()
    if (!active() || bridge.sessionSelectionGeneration !== selection) throw new Error('Native mode control target inactive')
    if (capability && capabilityNeedsApplication(backend)) throw new Error('Native mode control requires capability idle')
  }
  const assertIdle = (ownBusy = false) => {
    assertActive()
    if (!capabilityBackendIdle({ ...backend, ...(ownBusy ? { busy: false } : {}),
      controlDispatchPromises: new Set([...controls].filter(work => work !== pending)) })
      || backend.pendingRunIds.length || backend.localFollowUps?.length || bridge.capabilityHasPendingInteraction(backend)) {
      throw new Error('Native mode control requires actual idle')
    }
  }
  // Plan changes the active tool set. YOLO only changes subsequent permission decisions.
  const assertMutable = (kind: 'plan' | 'yolo') => kind === 'plan' ? assertIdle() : assertActive()
  const mutate = (kind: 'plan' | 'yolo', enabled: boolean): Promise<void> => {
    if (typeof enabled !== 'boolean' || pending) throw new Error('Native mode control unavailable')
    assertMutable(kind)
    const work = Promise.resolve().then(async () => {
      assertMutable(kind)
      const guard = { assertCurrent: assertActive, assertIdle, ownsBackend }
      if (kind === 'plan') await bridge.setMode(enabled ? 'plan' : 'build', guard)
      else await bridge.setYoloMode(enabled, guard)
      assertActive()
    })
    pending = work
    controls.add(work)
    const release = () => {
      controls.delete(work)
      if (pending === work) pending = undefined
      bridge.scheduleCapabilityApplications()
      if (ownsBackend() && backend.queueAutoReady === true) bridge.dispatchNextLocalFollowUp(backend)
    }
    void work.then(release, release)
    return work
  }
  check()
  return { assertCurrent: check, assertMutable, read: () => {
    check()
    return { backendId, mode: bridge.readNativeModeFact(backend, bridge.sessionInfoSnapshots?.get(backend)?.info) ?? null,
      subagents: bridge.effectiveSubagents(backend), yolo: bridge.yoloSessions.has(backend.key), active: active() && bridge.sessionSelectionGeneration === selection }
  }, setSubagents: async enabled => {
    assertActive()
    await bridge.setSubagentsMode(enabled, scope.sessionId, win!.webContents.id, assertActive)
  }, setPlan: enabled => mutate('plan', enabled), setYolo: enabled => mutate('yolo', enabled) }
}
