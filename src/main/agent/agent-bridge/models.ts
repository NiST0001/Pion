import type { NativeP4ModelsLease } from '../../../host/native/business/models'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { nativeThinkingLevels, type NativeP4ModelIdentity } from '../../../shared/desktop-protocol/native-p4-models'
import { getSupportedThinkingLevels } from '@earendil-works/pi-ai'
import { CAPABILITY_RUNTIME_COMMAND, DEFAULT_CAPABILITY_PREFERENCES } from '../../../shared/capability-settings'
import { readCapabilityRuntimeNotice, setSdkThinkingLevel } from '../capability-state'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import type { AgentCapabilities, ModelOption, SkillInfo } from '../../../shared/types'
import { loadAgentCapabilities } from '../capabilities'
import { projectNativeModelCatalogue, projectNativeModelIdentity } from './session-info-projection'
import type { BackendRecord } from '../types'
import type { BridgeRuntime, CapturedClient } from './runtime'

type ModelsPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable' | 'authService'
  | 'backendPool' | 'backendStillOwned' | 'capabilityControl' | 'capabilitySettings'
  | 'capturePendingScope' | 'dispatchNextLocalFollowUp' | 'ensureActiveBackend' | 'existingNativeBackend'
  | 'getActiveBackend' | 'getProjectTrust' | 'host' | 'nativeBackendAvailable' | 'nativeBackendRunning'
  | 'nativeExistingModelSnapshot' | 'pendingScopeOwned' | 'providerMutationInFlight'
  | 'providerVisibility' | 'publishNativeModelMetadataHint' | 'readBackendModels'
  | 'readCapabilityCommands' | 'refresh' | 'scheduleCapabilityApplications' | 'sessionModelPreferences'
  | 'sessionSelectionGeneration' | 'setCapabilityPreferenceError' | 'setThinkingLevel' | 'status'
  | 'subagentModelsRead' | 'waitForActiveBackend' | 'win'
>

/** Composition-only public metadata: never enters the lazy authentication factory. */
export function readNativeExistingSubagentModels(bridge: ModelsPort): { provider: string; id: string }[] | null {
  const snapshot = bridge.nativeExistingModelSnapshot
  if (!snapshot) return null
  try { snapshot.assertCurrent() } catch { return null }
  return snapshot.models.map(model => ({ ...model }))
}

export function captureNativeModelControl(bridge: ModelsPort, target: NativeConversationTarget, assertCurrent: () => void): NativeP4ModelsLease | null {
  assertCurrent()
  // Capability application can replace the runtime on the same client and path.
  const backend = bridge.existingNativeBackend(target, candidate => bridge.nativeBackendRunning(candidate)
    && !candidate.capability?.applyPromise)
  if (!backend) return null
  const client = backend.client, win = bridge.win, frame = win?.webContents.mainFrame
  const capability = backend.capability, epoch = capability?.epoch
  const live = backend.liveState!, backendId = live.backendId
  const path = backend.sessionPath!, cwd = backend.cwd, sessionId = target.sessionId
  const trust = JSON.stringify(bridge.getProjectTrust(cwd))
  const ownsBackend = () => win && bridge.win === win && !win.isDestroyed?.() && !win.webContents.isDestroyed?.()
    && win.webContents.mainFrame === frame && !frame?.detached
    && bridge.nativeBackendRunning(backend) && backend.client === client
    && backend.cwd === cwd && backend.sessionPath === path && backend.liveState === live && live.backendId === backendId
    && backend.capability === capability && capability?.epoch === epoch && !capability?.applyPromise
    && JSON.stringify(bridge.getProjectTrust(cwd)) === trust
  const assertLease = () => {
    assertCurrent()
    if (!ownsBackend()) throw new Error('Native model target retired')
  }
  assertLease()
  const assertIdentity = (state: { sessionId?: string; sessionFile?: string }) => {
    if (state.sessionId !== sessionId || state.sessionFile !== path) throw new Error('Native model identity unverified')
  }
  const read = async (): ReturnType<NativeP4ModelsLease['read']> => {
    assertLease()
    const state = await client.getState(); assertLease(); assertIdentity(state)
    const catalogue = await client.getAvailableModels(); assertLease()
    // Use the same resolver as SDK get_available_thinking_levels and the
    // same model sample as selected. With no model the SDK supplies defaults.
    const levels = state.model && typeof state.model.reasoning === 'boolean'
      ? getSupportedThinkingLevels(state.model) : await client.getAvailableThinkingLevels()
    assertLease()
    const models = projectNativeModelCatalogue(catalogue)
    const selected = state.model ? projectNativeModelIdentity(state.model) : null
    bridge.nativeExistingModelSnapshot = { assertCurrent: assertLease, models: models.map(({ provider, id }) => ({ provider, id })) }
    return { models, selected, thinkingLevels: nativeThinkingLevels(levels), thinking: state.thinkingLevel ?? null }
  }
  const mutate = (choice: NativeP4ModelIdentity | string): Promise<void> => {
    assertLease()
    const writers = backend.modelControlPromises ??= new Set()
    const pending = Promise.resolve().then(async () => {
      assertLease()
      if (typeof choice === 'string') {
        await bridge.setThinkingLevel(choice, { client, assertCurrent: assertLease })
        assertLease()
        return
      }
      // The transport identifies the UI option; the SDK setter selects and
      // authenticates by provider/id. The domain reads actual metadata once.
      await client.setModel(choice.provider, choice.id)
      assertLease()
      if (bridge.sessionModelPreferences) {
        try { await bridge.sessionModelPreferences.setSessionModel(path, { provider: choice.provider, modelId: choice.id }, assertLease) }
        catch (error) {
          assertLease()
          console.warn('[oneiron] model applied; session model preference save failed:', error)
          bridge.setCapabilityPreferenceError(backend, '模型已应用；会话模型偏好保存失败，可重新选择当前模型重试。')
        }
        assertLease()
      }
      // A silent SDK model switch needs a dirty hint, without a full refresh.
      bridge.publishNativeModelMetadataHint(backend, client, capability, epoch, live, 'model_change', true)
    })
    writers.add(pending)
    const release = () => {
      writers.delete(pending)
      bridge.scheduleCapabilityApplications()
      if (backend.queueAutoReady === true && ownsBackend() && bridge.nativeBackendAvailable(backend)) {
        bridge.dispatchNextLocalFollowUp(backend)
      }
    }
    void pending.then(release, release).catch(() => {
      console.warn('[oneiron] native model control follow-up failed')
    })
    return pending
  }
  return { backendId, assertCurrent: assertLease, read,
    setModel: model => mutate(model),
    setThinking: level => mutate(level) }
}

export async function readBackendModels(backend: BackendRecord): Promise<ModelOption[]> {
  const models = await backend.client.getAvailableModels()
  const options = models.map((model) => ({
    provider: model.provider,
    id: model.id,
    contextWindow: model.contextWindow,
    reasoning: model.reasoning
  }))
  return options
}

export async function getModels(bridge: ModelsPort): Promise<ModelOption[]> {
  const generation = bridge.sessionSelectionGeneration
  const key = bridge.activeKey
  const backend = await bridge.waitForActiveBackend()
  if (!backend) return []
  const client = backend.client
  const owned = () => generation === bridge.sessionSelectionGeneration && key === bridge.activeKey
    && bridge.getActiveBackend() === backend && backend.client === client
  let models: ModelOption[]
  try {
    models = await bridge.readBackendModels(backend)
  } catch {
    return []
  }
  // A malformed shell preference is not evidence that the SDK has no models.
  // Surface the read error without replacing configuration or active models.
  if (!owned()) return []
  return bridge.providerVisibility ? bridge.providerVisibility.filterModels(models) : models
}

export async function getSubagentModels(bridge: ModelsPort, ownerId: number): Promise<ModelOption[]> {
  const capturedWindow = bridge.win
  const assertOwner = (): void => {
    if (!capturedWindow || bridge.win !== capturedWindow || capturedWindow.webContents.id !== ownerId
      || capturedWindow.isDestroyed?.() || capturedWindow.webContents.isDestroyed?.()) {
      throw new Error('只允许所属主窗口读取子代理模型目录')
    }
  }
  assertOwner()
  if (!bridge.subagentModelsRead) {
    if (!bridge.providerMutationInFlight) bridge.authService().refreshForRead()
    const pending = bridge.authService().listAvailableModels()
    bridge.subagentModelsRead = { promise: pending }
    const clear = () => { if (bridge.subagentModelsRead?.promise === pending) bridge.subagentModelsRead = null }
    void pending.then(clear, clear)
  }
  const read = bridge.subagentModelsRead
  const models = await read.promise
  assertOwner()
  if (read.stale) throw new Error('子代理模型目录已失效，请重新读取')
  return models
}

export async function setModel(bridge: ModelsPort, provider: string, modelId: string): Promise<void> {
  bridge.assertHistoryAvailable()
  const generation = bridge.sessionSelectionGeneration
  const cwd = bridge.activeCwd
  const key = bridge.activeKey
  const win = bridge.win
  const frame = win?.webContents.mainFrame
  const preferences = bridge.sessionModelPreferences
  const backend = await bridge.ensureActiveBackend()
  const client = backend.client
  const scope = bridge.capturePendingScope(backend)
  const path = backend.sessionPath
  const assertOwner = () => {
    bridge.assertHistoryAvailable()
    if (generation !== bridge.sessionSelectionGeneration || cwd !== bridge.activeCwd
      || (key && key !== bridge.activeKey) || bridge.getActiveBackend() !== backend || backend.client !== client
      || !bridge.pendingScopeOwned(scope, backend) || backend.sessionPath !== path || bridge.sessionModelPreferences !== preferences
      || bridge.win !== win || (win && (win.isDestroyed?.() || win.webContents.isDestroyed?.()
        || win.webContents.mainFrame !== frame || frame?.detached))) {
      throw new Error('会话已切换，未更新当前会话模型')
    }
  }
  assertOwner()

  await bridge.capabilityControl(backend, () => client.setModel(provider, modelId))
  assertOwner()
  if (bridge.sessionModelPreferences) {
    const state = await client.getState()
    assertOwner()
    const sessionPath = state.sessionFile ?? backend.sessionPath
    if (sessionPath) {
      await bridge.sessionModelPreferences.setSessionModel(sessionPath, { provider, modelId }, assertOwner)
      assertOwner()
      bridge.setCapabilityPreferenceError(backend)
    }
  }
  await bridge.refresh()
}

export async function getSkills(bridge: ModelsPort): Promise<SkillInfo[]> {
  const backend = await bridge.waitForActiveBackend()
  if (!backend) return []
  try {
    const commands = await bridge.readCapabilityCommands(backend)
    return commands
      .filter((command) => command.source === 'skill' && command.name !== CAPABILITY_RUNTIME_COMMAND)
      .map((command) => ({
        name: command.name.replace(/^skill:/, ''),
        description: command.description,
        source: command.sourceInfo?.source
      }))
  } catch {
    return []
  }
}

/** Read-only catalogue projection; dynamic metadata needs an existing verified receipt. */
export async function getCapabilities(bridge: ModelsPort): Promise<AgentCapabilities> {
  const cwd = bridge.activeCwd ?? bridge.status.cwd
  if (!cwd) return { skills: [], tools: [] }
  const store = bridge.capabilitySettings
  const win = bridge.win
  const frame = win?.webContents.mainFrame
  const key = bridge.activeKey
  const path = bridge.activeSessionPath
  const generation = bridge.sessionSelectionGeneration
  const trust = bridge.getProjectTrust(cwd)
  const trustKey = JSON.stringify(trust)
  const backend = bridge.getActiveBackend()
  const client = backend?.client
  const state = backend?.capability
  const epoch = state?.epoch
  const assertOwned = () => {
    if (bridge.capabilitySettings !== store || bridge.win !== win || win?.isDestroyed?.() || win?.webContents.isDestroyed?.()
      || win?.webContents.mainFrame !== frame || frame?.detached || bridge.activeKey !== key || bridge.activeSessionPath !== path
      || bridge.sessionSelectionGeneration !== generation || (bridge.activeCwd ?? bridge.status.cwd) !== cwd
      || JSON.stringify(bridge.getProjectTrust(cwd)) !== trustKey || bridge.getActiveBackend() !== backend
      || (backend && (bridge.backendPool.get(backend.key) !== backend || backend.client !== client || backend.cwd !== cwd
        || backend.sessionPath !== path || backend.capability !== state || state?.epoch !== epoch))) {
      throw new Error('能力目录所属窗口、会话或信任状态已改变')
    }
  }
  const preferences = await store?.get() ?? DEFAULT_CAPABILITY_PREFERENCES
  assertOwned()
  let runtimeItems: Parameters<typeof loadAgentCapabilities>[2]['runtimeItems']
  if (backend?.phase === 'running' && bridge.backendStillOwned(backend) && state?.notice && state.commands && state.noticeClient === client
    && backend.capabilityNoticeEpoch === epoch && state.noticeTrust === trustKey && !state.applyPromise) {
    try {
      runtimeItems = readCapabilityRuntimeNotice(state.commands, { cwd, sessionPath: path,
        revision: state.appliedRevision, runtimeId: state.notice.runtimeId, retiredRuntimeIds: state.retiredRuntimeIds }).items
    } catch { /* Unknown dynamic metadata stays absent; never query/start the runtime here. */ }
  }
  const capabilities = await loadAgentCapabilities(cwd, trust.decision === 'trusted', {
    preferences, runtimeItems, creationEnabled: bridge.host?.creation?.enabled()
  })
  assertOwned()
  if (store && store.getSnapshot()?.revision !== preferences.revision) throw new Error('能力偏好已改变，请刷新目录')
  return capabilities
}

export async function getThinkingLevels(bridge: ModelsPort): Promise<string[]> {
  const backend = await bridge.waitForActiveBackend()
  if (!backend) return []
  try {
    return nativeThinkingLevels(await backend.client.getAvailableThinkingLevels())
  } catch {
    return []
  }
}

export async function setThinkingLevel(bridge: ModelsPort, level: string, native?: CapturedClient): Promise<void> {
  const exact = level as Parameters<RpcClient['setThinkingLevel']>[0]
  if (native) {
    native.assertCurrent()
    return setSdkThinkingLevel(native.client, exact)
  }
  const backend = await bridge.ensureActiveBackend()
  await bridge.capabilityControl(backend, () => backend.client.setThinkingLevel(exact))
  await bridge.refresh()
}
