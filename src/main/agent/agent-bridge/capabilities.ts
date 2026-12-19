import { SUBAGENT_CAPABILITY_ID } from '../../../shared/capabilities'
import { isAbsolute, resolve } from 'node:path'
import { stat } from 'node:fs/promises'
import {
  capabilityEnabled, CAPABILITY_RUNTIME_COMMAND, type CapabilitySettingsSnapshot,
  type CapabilitySettingsUpdate
} from '../../../shared/capability-settings'
import type { CapabilitySettingsStore } from '../../capability-settings'
import { readCapabilityResources } from '../../capability-catalogue'
import {
  capabilityApplication, capabilityBackendIdle, capabilityCommandFrom, capabilityNeedsApplication,
  markCapabilityResourcesChanged, newBackendCapabilityState, readCapabilityRuntimeNotice,
  rememberCapabilityRuntimeItems, type CapabilityCommands
} from '../capability-state'
import { DEFAULT_SUBAGENTS_ENABLED } from '../../../shared/subagents'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type CapabilitiesPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'applyCapabilitySettings'
  | 'backendKeysBySessionPath' | 'backendPool' | 'backendStillOwned' | 'capabilityHasPendingInteraction'
  | 'capabilityScheduleQueued' | 'capabilitySettings' | 'desiredModes' | 'dispatchLifecycle'
  | 'dispatchNextLocalFollowUp' | 'getActiveBackend' | 'getCapabilitySettings' | 'getProjectTrust'
  | 'host' | 'movingWorktree' | 'nativeDrafts' | 'openSessionManager' | 'pendingRequests'
  | 'promoteLocalFollowUp' | 'pushQueueSnapshot' | 'pushSessionInfo' | 'readCapabilityCommands'
  | 'retireRuntimeSources' | 'runStore' | 'scheduleCapabilityApplications' | 'sessionModelPreferences'
  | 'sessionSelectionGeneration' | 'setCapabilityPreferenceError' | 'setStatus'
  | 'startCapabilityApplication' | 'status' | 'stopping' | 'updateRunSession' | 'win'
>

export function configureCapabilitySettings(bridge: CapabilitiesPort, store: CapabilitySettingsStore): void {
  if (bridge.capabilitySettings) throw new Error('能力开关设置已配置')
  bridge.capabilitySettings = store
  store.onChanged(preferences => {
    for (const backend of bridge.backendPool.values()) {
      const state = backend.capability ??= newBackendCapabilityState(preferences.revision)
      state.requestedRevision = preferences.revision
      if (!state.applyPromise) state.state = 'pending'
    }
    bridge.scheduleCapabilityApplications()
  })
}

/** Host composition hook after a package mutation or creation module toggle.
 * Registers existing runtimes only; the normal capability gate owns reloads. */
export function notifyPluginResourcesChanged(bridge: CapabilitiesPort, _source?: 'creation'): void {
  if (bridge.stopping) return
  const preferences = bridge.capabilitySettings?.getSnapshot()
  if (!preferences) return
  for (const backend of bridge.backendPool.values()) {
    if (backend.phase !== 'running' && backend.phase !== 'starting') continue
    const state = backend.capability ??= newBackendCapabilityState(preferences.revision)
    markCapabilityResourcesChanged(state)
  }
  bridge.scheduleCapabilityApplications()
}

/** Metadata only. Captures the actual selected cwd and live window, never starts an Agent. */
function captureCapabilitySettings(bridge: CapabilitiesPort, cwd: string | undefined, assertCurrent: () => void) {
  if (cwd !== undefined && (typeof cwd !== 'string' || !cwd
    || !isAbsolute(cwd) || resolve(cwd) !== cwd || /[\u0000-\u001f\u007f]/.test(cwd))) throw new Error('能力设置项目目录无效')
  const store = bridge.capabilitySettings
  if (!store) throw new Error('能力开关设置尚未配置')
  const win = bridge.win
  const frame = win?.webContents.mainFrame
  const selectedCwd = bridge.activeCwd
  const generation = bridge.sessionSelectionGeneration
  const key = bridge.activeKey
  const sessionPath = bridge.activeSessionPath
  const trust = cwd === undefined ? undefined : bridge.getProjectTrust(cwd)
  const trustKey = JSON.stringify(trust)
  const assertOwned = () => {
    assertCurrent()
    if (!win || bridge.win !== win || win.isDestroyed?.() || win.webContents.isDestroyed?.()
      || win.webContents.mainFrame !== frame || frame?.detached || bridge.capabilitySettings !== store
      || (cwd !== undefined && (cwd !== bridge.activeCwd || bridge.activeCwd !== selectedCwd
        || generation !== bridge.sessionSelectionGeneration || key !== bridge.activeKey || sessionPath !== bridge.activeSessionPath
        || JSON.stringify(bridge.getProjectTrust(cwd)) !== trustKey))) throw new Error('能力设置所属窗口、项目或信任状态已改变')
  }
  assertOwned()
  return { store, assertOwned, trusted: trust?.decision === 'trusted' }
}

export async function readCapabilityCommands(
  bridge: CapabilitiesPort,
  backend: BackendRecord,
  revision?: number,
  replacement = false
): Promise<CapabilityCommands> {
  const state = backend.capability
  if (!state) return backend.client.getCommands()
  const client = backend.client
  if (state.noticeClient && state.noticeClient !== client) {
    state.notice = undefined
    state.commands = undefined
    throw new Error('能力回执所属客户端已改变')
  }
  // A polling settings page must not inspect a partially replaced runtime.
  if (state.applyPromise && revision === undefined) return state.commands ?? []
  const trust = JSON.stringify(bridge.getProjectTrust(backend.cwd))
  if (state.noticeTrust !== undefined && state.noticeTrust !== trust) throw new Error('能力回执所属项目信任已改变')
  if (state.commandsPromise) return state.commandsPromise
  const cwd = backend.cwd
  const sessionPath = backend.sessionPath
  const generation = bridge.dispatchLifecycle(backend).generation
  const epoch = state.epoch
  const runtimeId = state.notice?.runtimeId
  const pending = (async () => {
    const commands = await client.getCommands()
    if (!bridge.backendStillOwned(backend) || backend.client !== client || backend.capability !== state
      || backend.cwd !== cwd || backend.sessionPath !== sessionPath || state.epoch !== epoch
      || JSON.stringify(bridge.getProjectTrust(cwd)) !== trust
      || bridge.dispatchLifecycle(backend).generation !== generation) throw new Error('能力运行时所属会话已改变')
    let notice: ReturnType<typeof readCapabilityRuntimeNotice>
    try {
      notice = readCapabilityRuntimeNotice(commands, { cwd, sessionPath, revision: replacement ? undefined : revision ?? state.appliedRevision,
        runtimeId, retiredRuntimeIds: state.retiredRuntimeIds })
    } catch {
      throw new Error('能力运行时回执来源或身份未确认')
    }
    const desired = bridge.capabilitySettings?.getSnapshot()
    if (!desired || notice.revision > desired.revision || (replacement && revision !== undefined && notice.revision < revision)) throw new Error('能力运行时修订尚未确认')
    state.notice = notice
    backend.capabilityNoticeEpoch = epoch
    state.noticeClient = client
    state.noticeTrust = trust
    rememberCapabilityRuntimeItems(state, client, notice, trust)
    // Only these three command receipts are needed across a replacement.
    // Never cache arbitrary extension descriptions or private source metadata.
    const receipts = commands.filter(command => [CAPABILITY_RUNTIME_COMMAND, 'plan', 'pion-subagents'].includes(command.name))
    state.commands = receipts.map(command => ({ name: command.name, source: command.source,
      description: command.description,
      sourceInfo: { path: command.sourceInfo.path, source: command.sourceInfo.source,
        scope: command.sourceInfo.scope, origin: command.sourceInfo.origin } }))
    return commands
  })()
  state.commandsPromise = pending
  try { return await pending }
  finally { if (state.commandsPromise === pending) state.commandsPromise = undefined }
}

export async function getCapabilitySettings(
  bridge: CapabilitiesPort,
  cwd?: string,
  assertCurrent: () => void = () => undefined,
  preset = false
): Promise<CapabilitySettingsSnapshot> {
  const scope = captureCapabilitySettings(bridge, cwd, assertCurrent)
  const preferences = await scope.store.get()
  scope.assertOwned()
  const backend = cwd === undefined ? undefined : bridge.getActiveBackend() ?? undefined
  const backendClient = backend?.client
  const backendPath = backend?.sessionPath
  const backendCapability = backend?.capability
  const capabilityEpoch = backendCapability?.epoch
  const resourceGeneration = backendCapability?.resourceGeneration
  const assertRuntime = () => {
    if (!preset && backend && (bridge.getActiveBackend() !== backend || backend.client !== backendClient || backend.sessionPath !== backendPath
      || backend.capability !== backendCapability || backend.capability?.epoch !== capabilityEpoch
      || backend.capability?.resourceGeneration !== resourceGeneration)) throw new Error('能力设置所属运行时已改变')
  }
  let runtimeNotice = backend?.capability?.noticeClient === backendClient ? backend?.capability?.notice : undefined
  let unavailable = false
  if (!preset && backend && backend.cwd === cwd && backend.phase === 'running' && !backend.historyMutation && !backend.historyStopFailed) {
    try {
      await bridge.readCapabilityCommands(backend)
      runtimeNotice = backend.capability?.noticeClient === backendClient ? backend.capability?.notice : undefined
    } catch { unavailable = true; runtimeNotice = undefined }
    scope.assertOwned()
    assertRuntime()
  }
  const trust = cwd === undefined ? undefined : JSON.stringify(bridge.getProjectTrust(cwd))
  if (runtimeNotice?.cwd !== cwd || runtimeNotice?.sessionPath !== backend?.sessionPath
    || backend?.capability?.noticeTrust !== trust) runtimeNotice = undefined
  const catalogue = backend?.capability?.catalogue
  const runtimeItems = catalogue && catalogue.client === backendClient && catalogue.cwd === cwd && catalogue.trust === trust
    ? catalogue.items.map(item => unavailable || !runtimeNotice || backend?.capability?.applyPromise
      ? { ...item, available: false, unavailableReason: '所属运行时当前来源未确认。' } : item)
    : runtimeNotice?.items
  const creationEnabled = bridge.host?.creation?.enabled()
  let resources = await readCapabilityResources({ cwd, projectTrusted: scope.trusted, preferences, runtimeItems, creationEnabled })
  scope.assertOwned()
  assertRuntime()
  if (!preset && catalogue && runtimeItems && catalogue.client === backendClient && catalogue.cwd === cwd && catalogue.trust === trust) {
    if (catalogue.sourceRevision && catalogue.sourceRevision !== resources.catalogueRevision) {
      // Saved preferences are excluded from this source revision. A real
      // package/config/source change retires missing historical slots.
      resources = await readCapabilityResources({ cwd, projectTrusted: scope.trusted, preferences, runtimeItems: runtimeNotice?.items, creationEnabled })
      scope.assertOwned()
      assertRuntime()
      if (backend?.capability?.catalogue === catalogue) catalogue.items = runtimeNotice?.items.map(item => ({ ...item })) ?? []
    }
    if (backend?.capability?.catalogue === catalogue) catalogue.sourceRevision = resources.catalogueRevision
  }
  // Never spread resources: extension/skill/prompt/theme paths are private.
  return { ...(cwd !== undefined ? { cwd } : {}), revision: preferences.revision,
    catalogueRevision: resources.catalogueRevision, items: resources.items.map(item => ({
      id: item.id, kind: item.kind, name: item.name, label: item.label, description: item.description,
      origin: item.origin, enabled: item.enabled, available: item.available,
      ...(item.unavailableReason ? { unavailableReason: item.unavailableReason } : {})
    })), notices: [...new Set([...resources.notices, ...(runtimeNotice?.notices ?? []),
      ...[...bridge.backendPool.values()].flatMap(backend => backend.capability?.error ? [backend.capability.error] : []),
      ...(unavailable || (backend && !runtimeNotice) ? ['所属运行时能力回执暂不可用；动态目录保持未知，未重载或连接。'] : [])])],
    application: capabilityApplication([...bridge.backendPool.values()], preferences.revision) }
}

export async function updateCapabilitySettings(
  bridge: CapabilitiesPort,
  request: CapabilitySettingsUpdate,
  assertCurrent: () => void = () => undefined
): Promise<CapabilitySettingsSnapshot> {
  if (!request || typeof request !== 'object' || Array.isArray(request)
    || Object.keys(request).some(key => !['cwd', 'expectedRevision', 'catalogueRevision', 'change'].includes(key))
    || !Number.isSafeInteger(request.expectedRevision) || request.expectedRevision < 0
    || typeof request.catalogueRevision !== 'string' || !/^[a-f0-9]{64}$/.test(request.catalogueRevision)) throw new Error('能力开关请求无效')
  const cwd = request.cwd
  const expectedRevision = request.expectedRevision
  const catalogueRevision = request.catalogueRevision
  const change = structuredClone(request.change)
  const scope = captureCapabilitySettings(bridge, cwd, assertCurrent)
  // A preset replaces defaults, independent of the registrations being
  // replaced by the previous preset. Individual switches still require their exact catalogue.
  const preset = change?.type === 'preset'
  const current = await bridge.getCapabilitySettings(cwd, scope.assertOwned, preset)
  scope.assertOwned()
  if ((!preset && current.catalogueRevision !== catalogueRevision) || current.revision !== expectedRevision) throw new Error('能力目录或设置已变更，请刷新后重试')
  const saved = await scope.store.update(expectedRevision, change, current.items, scope.assertOwned)
  scope.assertOwned()
  // Return the committed desired value immediately, not a read that waits on
  // its own runtime replacement (or races an empty session's allocated path).
  return { ...current, revision: saved.revision,
    items: current.items.map(item => ({ ...item, enabled: capabilityEnabled(saved, item.id, item.kind, item.enabled) })),
    application: capabilityApplication([...bridge.backendPool.values()], saved.revision) }
}

export function setCapabilityPreferenceError(bridge: CapabilitiesPort, backend: BackendRecord, error?: string): void {
  const state = backend.capability
  if (!state) return
  const previous = state.error
  state.error = error
  if (bridge.getActiveBackend() === backend && bridge.activeSessionPath === backend.sessionPath
    && (error || (previous && bridge.status.error === previous))) bridge.setStatus({ error })
}

export function retryKnownCapabilityApplication(bridge: CapabilitiesPort, backend: BackendRecord): void {
  const state = backend.capability
  if (state?.state === 'failed') {
    state.attemptedRevision = undefined
    state.state = 'pending'
  }
  bridge.scheduleCapabilityApplications()
}

export function capabilityHasPendingInteraction(bridge: CapabilitiesPort, backend: BackendRecord): boolean {
  return bridge.pendingRequests.getToolPermissionRequests().some(request => bridge.pendingRequests.getToolPermission(request.id)?.backendKey === backend.key)
    || bridge.pendingRequests.getExtensionUiRequests().some(request => bridge.pendingRequests.getExtensionUi(request.id)?.backendKey === backend.key)
}

/** Only explicit saves and reliable lifecycle/operation close hooks call this. Never a getter. */
export function scheduleCapabilityApplications(bridge: CapabilitiesPort): void {
  if (!bridge.capabilitySettings || bridge.capabilityScheduleQueued || bridge.stopping) return
  bridge.capabilityScheduleQueued = true
  queueMicrotask(() => {
    bridge.capabilityScheduleQueued = false
    for (const backend of bridge.backendPool.values()) {
      if (bridge.startCapabilityApplication(backend)) break
    }
  })
}

export function startCapabilityApplication(bridge: CapabilitiesPort, backend: BackendRecord): Promise<void> | undefined {
  const state = backend.capability
  if (!state || state.applyPromise || bridge.nativeDrafts?.get(backend.key) === null || !capabilityNeedsApplication(backend)
    || (state.attemptedRevision === state.requestedRevision
      && (state.attemptedResourceGeneration ?? 0) === (state.resourceGeneration ?? 0)) || !bridge.backendStillOwned(backend)
    || !bridge.win || bridge.win.isDestroyed?.() || bridge.win.webContents.isDestroyed?.() || bridge.win.webContents.mainFrame?.detached
    || !capabilityBackendIdle(backend) || bridge.capabilityHasPendingInteraction(backend)) return
  state.attemptedRevision = state.requestedRevision
  state.attemptedResourceGeneration = state.resourceGeneration ?? 0
  const resourceGeneration = state.attemptedResourceGeneration
  state.state = 'applying'
  state.epoch = {}
  // Reserve synchronously, before the first state/FS/RPC await.
  const operation = Promise.resolve().then(() => bridge.applyCapabilitySettings(backend, resourceGeneration))
  state.applyPromise = operation
  const settled = () => {
    if (state.applyPromise !== operation) return
    state.applyPromise = undefined
    const verifiedEpoch = backend.capabilityNoticeEpoch === state.epoch
    state.epoch = {}
    if (verifiedEpoch) backend.capabilityNoticeEpoch = state.epoch
    if (!bridge.backendStillOwned(backend)) return
    bridge.scheduleCapabilityApplications()
    if (!capabilityNeedsApplication(backend)) {
      const idleInput = state.idleInputRunId
      state.idleInputRunId = undefined
      const index = idleInput ? backend.localFollowUps?.findIndex(item => item.runId === idleInput) ?? -1 : -1
      if (index >= 0) {
        void bridge.promoteLocalFollowUp(backend, index).catch(() => {
          if (!bridge.backendStillOwned(backend)) return
          bridge.runStore.update(idleInput!, run => { if (run.state === 'queued') run.error = '能力已应用，但输入尚未发送；请手动重试该排队项。' })
          bridge.pushQueueSnapshot(backend)
        })
      } else bridge.dispatchNextLocalFollowUp(backend)
    }
    void bridge.pushSessionInfo()
  }
  void operation.then(settled, () => { state.state = 'failed'; settled() })
  return operation
}

export async function applyCapabilitySettings(
  bridge: CapabilitiesPort,
  backend: BackendRecord,
  resourceGeneration = backend.capability?.resourceGeneration ?? 0
): Promise<void> {
  const store = bridge.capabilitySettings!
  const capability = backend.capability!
  const client = backend.client
  const cwd = backend.cwd
  const originalPath = backend.sessionPath
  const draft = bridge.nativeDrafts?.get(backend.key)
  let expectedPath = originalPath
  const lifecycle = bridge.dispatchLifecycle(backend)
  const generation = lifecycle.generation
  const win = bridge.win
  const frame = win?.webContents.mainFrame
  const trust = JSON.stringify(bridge.getProjectTrust(cwd))
  const preference = backend.subagentsEnabled ?? DEFAULT_SUBAGENTS_ENABLED
  const modelPreferences = bridge.sessionModelPreferences
  const mode = bridge.desiredModes.get(backend.key) ?? backend.modePrimed ?? 'build'
  let modelToRemember: { provider: string; modelId: string } | undefined
  const assertOwned = () => {
    if (!bridge.backendStillOwned(backend) || backend.client !== client || backend.cwd !== cwd
      || backend.sessionPath !== expectedPath || backend.capability !== capability || bridge.capabilitySettings !== store
      || lifecycle.generation !== generation || (win && (bridge.win !== win || win.isDestroyed?.()
        || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached))
      || JSON.stringify(bridge.getProjectTrust(cwd)) !== trust || !capabilityBackendIdle(backend) || bridge.capabilityHasPendingInteraction(backend)
      || bridge.movingWorktree(cwd)) throw new Error('能力应用所属会话或实际空闲状态已改变')
  }
  try {
    if (capability.commandsPromise) await capability.commandsPromise.catch(() => undefined)
    const preferences = await store.get()
    assertOwned()
    const before = await client.getState()
    assertOwned()
    if (before.isStreaming !== false || before.isCompacting !== false || before.pendingMessageCount !== 0
      || before.sessionFile !== originalPath) throw new Error('SDK 尚未确认能力应用所需的空闲会话身份')
    let persisted = false
    if (originalPath) {
      try {
        const file = await stat(originalPath)
        if (!file.isFile()) throw new Error('会话不是普通文件')
        persisted = true
      } catch (error) { if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error }
      assertOwned()
    }
    if (persisted) {
      // Opening a missing allocated path would silently create a different session.
      const manager = bridge.openSessionManager(originalPath!)
      if (resolve(manager.getCwd()) !== cwd || manager.getSessionId() !== before.sessionId) throw new Error('持久会话归属已改变')
    } else if (before.messageCount !== 0) throw new Error('未落盘会话包含消息，未替换运行时')
    assertOwned()
    const previousRuntime = capability.notice?.runtimeId


    // Public RPC awaits shutdown and recreates the runtime even for the SAME path.
    // No private command, /reload, prompt, stop or replacement transport is used.
    const result = persisted ? await client.switchSession(originalPath!) : await client.newSession()
    // A cancelled SDK switch/new is a negative receipt: its old runtime is
    // still live. Do not retire its source, cache, id or MCP observation.
    if (result.cancelled) throw new Error('扩展取消了能力运行时替换')
    assertOwned()
    capability.retiredRuntimeIds = previousRuntime ? [previousRuntime] : []
    bridge.retireRuntimeSources(backend)
    if (backend.mcpStatus) backend.mcpStatus.expired = true
    capability.notice = undefined
    capability.noticeTrust = undefined
    capability.commands = undefined
    const after = await client.getState()
    assertOwned()
    if (after.isStreaming !== false || after.isCompacting !== false || after.pendingMessageCount !== 0
      || (persisted && (after.sessionFile !== originalPath || after.sessionId !== before.sessionId))
      || (!persisted && after.messageCount !== 0)) throw new Error('替代运行时会话身份未确认')


    if (!persisted && after.sessionFile !== originalPath) {
      if (after.sessionFile && (!isAbsolute(after.sessionFile) || resolve(after.sessionFile) !== after.sessionFile)) throw new Error('替代运行时路径无效')
      if (originalPath && bridge.backendKeysBySessionPath.get(originalPath) === backend.key) bridge.backendKeysBySessionPath.delete(originalPath)
      backend.sessionPath = expectedPath = after.sessionFile
      if (expectedPath) {
        bridge.backendKeysBySessionPath.set(expectedPath, backend.key)
        bridge.updateRunSession(backend, expectedPath, after.sessionId)
      }
      if (bridge.activeKey === backend.key && bridge.activeSessionPath === originalPath) bridge.activeSessionPath = expectedPath
    }
    // Let an overlapping committed file write publish its main-owned revision
    // before checking the child factory's immutable snapshot receipt.
    await store.get()
    assertOwned()
    const commands = await bridge.readCapabilityCommands(backend, preferences.revision, true)
    assertOwned()
    // A concurrent committed save may be picked up by the factory. Accept
    // only its verified revision within the desired store's real range.
    const acknowledged = readCapabilityRuntimeNotice(commands, { cwd, sessionPath: expectedPath,
      retiredRuntimeIds: capability.retiredRuntimeIds })
    const appliedRevision = acknowledged.revision
    // Restore exact model/thinking, including unsaved picker choices. Never choose a fallback.
    const modelChanged = before.model?.provider !== after.model?.provider || before.model?.id !== after.model?.id
    if (before.model && modelChanged) {
      await client.setModel(before.model.provider, before.model.id)
      assertOwned()
    } else if (!before.model && after.model) throw new Error('空会话原无模型，替代运行时意外选择了模型')
    if (modelChanged || after.thinkingLevel !== before.thinkingLevel) {
      await client.setThinkingLevel(before.thinkingLevel)
      assertOwned()
    }
    if (before.sessionName !== after.sessionName) {
      if (!before.sessionName) throw new Error('替代运行时意外设置了原本未命名的会话')
      await client.setSessionName(before.sessionName)
      assertOwned()
    }
    if (before.steeringMode !== after.steeringMode) { await client.setSteeringMode(before.steeringMode); assertOwned() }
    if (before.followUpMode !== after.followUpMode) { await client.setFollowUpMode(before.followUpMode); assertOwned() }
    if (before.autoCompactionEnabled !== after.autoCompactionEnabled) { await client.setAutoCompaction(before.autoCompactionEnabled); assertOwned() }
    if (!capability.planCommandPath || !capabilityCommandFrom(commands, 'plan', capability.planCommandPath)) throw new Error('Oneiron 计划模式命令来源未确认')
    if (await client.prompt(mode === 'plan' ? '/plan start' : '/plan exit') !== 'handled') throw new Error('Oneiron 模式恢复未被原生命令处理')
    assertOwned()
    backend.modePrimed = mode
    const restoreSubagents = preference && capabilityEnabled(store.getSnapshot()!, SUBAGENT_CAPABILITY_ID, 'subagent')
    if (restoreSubagents !== acknowledged.subagentsEnabled) {
      // Named native factory source; an arbitrary same-name plugin is not sufficient.
      if (!capabilityCommandFrom(commands, 'pion-subagents', '<inline:pion-subagents>')) throw new Error('Oneiron 子代理命令来源未确认')
      if (await client.prompt(restoreSubagents ? '/pion-subagents on' : '/pion-subagents off') !== 'handled') throw new Error('Oneiron 子代理偏好未恢复')
      assertOwned()
    }
    backend.subagentsEnabled = preference // Effective global off is NOT the user's session preference.
    await bridge.readCapabilityCommands(backend, appliedRevision)
    assertOwned()
    const final = await client.getState()
    assertOwned()
    if (final.sessionFile !== expectedPath || final.sessionId !== after.sessionId || final.sessionName !== before.sessionName
      || final.isStreaming !== false || final.isCompacting !== false || final.pendingMessageCount !== 0
      || (!persisted && final.messageCount !== 0)
      || final.model?.provider !== before.model?.provider || final.model?.id !== before.model?.id
      || final.thinkingLevel !== before.thinkingLevel) throw new Error('能力应用后的会话、名称或模型未确认')
    if (draft && draft.backend === backend && draft.client === client && draft.backendId === backend.liveState?.backendId
      && bridge.nativeDrafts.get(backend.key) === draft && final.sessionFile && final.sessionId) {
      draft.target = Object.freeze({ ...draft.target, sessionPath: final.sessionFile, sessionId: final.sessionId })
    }
    if (!persisted && expectedPath && expectedPath !== originalPath && before.model) {
      modelToRemember = { provider: before.model.provider, modelId: before.model.id }
    }
    capability.appliedRevision = appliedRevision
    capability.retiredRuntimeIds = [] // All older read RPCs are fenced by their captured epoch.
    capability.appliedResourceGeneration = resourceGeneration
    capability.state = capability.requestedRevision === appliedRevision
      && (capability.resourceGeneration ?? 0) === resourceGeneration ? 'applied' : 'pending'
  } catch (error) {
    capability.state = 'failed'
    // The actual replacement Promise has settled; a later explicit action
    // may retry. RuntimeHost retains its own unfinished resource operations.
    throw error
  }
  // Shell preference storage is independent of the verified SDK replacement.
  // Preserve the old path's entry and allow explicit model-save retry on failure.
  if (modelToRemember && expectedPath && modelPreferences) {
    const assertPreferenceOwned = () => {
      assertOwned()
      if (bridge.sessionModelPreferences !== modelPreferences) throw new Error('会话模型偏好存储已改变')
    }
    try {
      assertPreferenceOwned()
      await modelPreferences.setSessionModel(expectedPath, modelToRemember, assertPreferenceOwned)
      assertPreferenceOwned()
      bridge.setCapabilityPreferenceError(backend)
    } catch (error) {
      console.warn('[oneiron] capability applied; session model preference save failed:', error)
      try { assertPreferenceOwned() } catch { return }
      bridge.setCapabilityPreferenceError(backend, '能力已应用；会话模型偏好保存失败，可重新选择当前模型重试。')
    }
  }
}
