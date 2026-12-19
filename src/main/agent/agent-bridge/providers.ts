import type { BridgeProviderAuthPort } from '../../../host/native/business/auth-source'
import { randomUUID } from 'node:crypto'
import { capabilityBackendIdle } from '../capability-state'
import type { AddModelProviderInput, ModelOption, ModelProviderAuthType, ModelProviderInfo } from '../../../shared/types'
import { describeLoginFailure, type LoginStage } from '../provider-auth-ui'
import { ProviderAuthService } from '../../provider-auth'
import type { ProviderAuthOperation } from '../types'
import type { BridgeRuntime } from './runtime'

interface NativeProviderOperation {
  operationId: string
  register(operation: ProviderAuthOperation): void
  assertCurrent(): void
}

type ProvidersPort = Pick<BridgeRuntime,
  | 'assertHistoryAvailable' | 'authService' | 'backendPool' | 'beginProviderMutation'
  | 'capabilityHasPendingInteraction' | 'configStore' | 'getActiveBackend' | 'getModelProviders' | 'host'
  | 'hostServicesClosing' | 'loginModelProvider' | 'logoutModelProvider' | 'nativeAuthObserver'
  | 'nativeProviderCatalogue' | 'pendingRequests' | 'providerAuthOperation' | 'providerAuthUi'
  | 'providerMutationInFlight' | 'providerVisibility' | 'readBackendModels'
  | 'reloadBackendsAfterProviderMutation' | 'sessionInfoSnapshots' | 'stopBackend' | 'stopping'
  | 'subagentModelsRead' | 'win'
>

export async function openModelProviderAuthUrl(bridge: ProvidersPort, value: string): Promise<void> {
  await bridge.providerAuthUi.openUrl(value)
}

export function cancelModelProviderAuth(bridge: ProvidersPort): void {
  bridge.providerAuthUi.cancel(bridge.providerAuthOperation)
}

export async function getModelProviders(bridge: ProvidersPort): Promise<ModelProviderInfo[]> {
  if (!bridge.providerMutationInFlight) bridge.authService().refreshForRead()
  const providers = await bridge.authService().listProviders()
  return bridge.providerVisibility ? bridge.providerVisibility.projectProviders(providers) : providers
}

export async function setModelProviderEnabled(
  bridge: ProvidersPort,
  providerId: string,
  enabled: boolean,
  ownerId: number
): Promise<ModelProviderInfo[]> {
  const win = bridge.win
  const frame = win?.webContents.mainFrame
  const store = bridge.providerVisibility
  const assertOwner = (): void => {
    if (bridge.stopping || !win || bridge.win !== win || win.webContents.id !== ownerId || win.isDestroyed?.()
      || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached
      || bridge.providerVisibility !== store) {
      throw new Error('只允许所属主窗口设置提供商显示')
    }
  }
  assertOwner()
  if (typeof providerId !== 'string' || !/^[a-z0-9][a-z0-9._-]{0,127}(?![\s\S])/.test(providerId)
    || typeof enabled !== 'boolean') throw new Error('提供商显示设置无效')
  if (!store) throw new Error('提供商显示设置未接入')
  const providers = await bridge.getModelProviders()
  assertOwner()
  if (!providers.some((provider) => provider.id === providerId)) throw new Error('提供商不存在')
  // No provider mutation/reload, SDK enablement, credential change or model fallback.
  await store.setEnabled(providerId, enabled, assertOwner)
  assertOwner()
  const updated = await store.projectProviders(providers)
  assertOwner()
  return updated
}

/** Composition-only global auth binding. Merely constructing/reading the port
 * never materializes the authentication factory or loads its credential source. */
export function captureNativeProviderAuthPort(bridge: ProvidersPort, assertOwner: () => void, observer: () => void): BridgeProviderAuthPort {
  if (!bridge.host?.nativeProviderAuth) throw new Error('Native authentication composition unavailable')
  const win = bridge.win, frame = win?.webContents.mainFrame
  const guard = () => {
    assertOwner()
    if (bridge.hostServicesClosing || !win || bridge.win !== win || win.isDestroyed?.()
      || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached) throw new Error('Native authentication owner retired')
  }
  guard()
  bridge.nativeAuthObserver = () => { try { guard(); observer() } catch { /* retired observers never publish */ } }
  return {
    assertOwner: guard,
    getCurrentOperation: () => bridge.providerAuthOperation,
    readProviders: () => { guard(); return bridge.nativeProviderCatalogue?.map(provider => ({ id: provider.id,
      authMethods: provider.authMethods.map(method => ({ type: method.type, interactive: method.interactive })) })) ?? null },
    prepare: async () => {
      guard(); bridge.beginProviderMutation()
      try {
        bridge.nativeProviderCatalogue = null
        const service = bridge.authService()
        service.invalidate()
        const providers = await service.listProviders()
        guard()
        bridge.nativeProviderCatalogue = providers
      } finally { bridge.providerMutationInFlight = false }
    },
    begin: (operation, provider, authType, operationId, register) => {
      guard()
      const bind = (actual: ProviderAuthOperation) => {
        guard()
        register({ operation: actual, ui: bridge.providerAuthUi })
      }
      return operation === 'login'
        ? bridge.loginModelProvider(provider, authType, { operationId, register: bind, assertCurrent: guard }).then(() => undefined)
        : bridge.logoutModelProvider(provider, { operationId, register: bind, assertCurrent: guard }).then(() => undefined)
    }
  }
}

export function beginProviderMutation(bridge: ProvidersPort): void {
  bridge.assertHistoryAvailable()
  if (bridge.providerMutationInFlight) {
    throw new Error('已有提供商配置或认证操作正在进行')
  }
  bridge.providerMutationInFlight = true
}

export async function reloadBackendsAfterProviderMutation(bridge: ProvidersPort, providerId: string): Promise<ModelOption[]> {
  // Existing runs keep their captured runtime; retire only idle users of this provider.
  const affected = [...bridge.backendPool.values()].filter(backend =>
    bridge.sessionInfoSnapshots?.get(backend)?.info.provider === providerId
    && capabilityBackendIdle(backend) && !backend.capability?.applyPromise
    && !bridge.capabilityHasPendingInteraction(backend))
  await Promise.all(affected.map(backend => bridge.stopBackend(backend.key)))
  const backend = bridge.getActiveBackend()
  if (!backend) return []
  const models = await bridge.readBackendModels(backend)
  return bridge.providerVisibility ? await bridge.providerVisibility.filterModels(models) : models
}

async function refreshProviderCatalogue(
  bridge: ProvidersPort,
  providerId: string, service: ProviderAuthService, native?: NativeProviderOperation
): Promise<ModelProviderInfo[]> {
  native?.assertCurrent()
  await bridge.reloadBackendsAfterProviderMutation(providerId)
  native?.assertCurrent()
  return service.listProviders()
}

export async function loginModelProvider(
  bridge: ProvidersPort,
  providerId: string,
  authType: ModelProviderAuthType,
  native?: NativeProviderOperation
): Promise<ModelProviderInfo[]> {
  native?.assertCurrent()
  bridge.beginProviderMutation()
  const operation: ProviderAuthOperation = {
    id: native?.operationId ?? randomUUID(),
    controller: new AbortController()
  }
  bridge.providerAuthOperation = operation
  const signal = operation.controller.signal
  const assertNotCancelled = () => {
    if (signal.aborted) throw new Error('提供商认证已取消，未启动登录。')
  }
  let stage: LoginStage = 'preparing'
  try {
    native?.register(operation)
    native?.assertCurrent()
    assertNotCancelled()
    const service = bridge.authService()
    const catalogue = await service.listProviders()
    native?.assertCurrent()
    assertNotCancelled()
    const provider = catalogue
      .find((candidate) => candidate.id === providerId.trim())
    if (!provider) throw new Error(`未知提供商：${providerId}`)
    bridge.providerAuthUi.setState({
      operationId: operation.id,
      providerId: provider.id,
      providerName: provider.name,
      authType,
      phase: 'starting',
      message: '正在启动 Pi 提供商认证...',
      startedAt: Date.now()
    })

    native?.assertCurrent()
    assertNotCancelled()
    bridge.nativeProviderCatalogue = null
    stage = 'invoked'
    let acceptingEvents = true
    try {
      await service.login(provider.id, authType, {
        signal,
        prompt: (prompt) => acceptingEvents ? bridge.providerAuthUi.prompt(operation, provider.name, prompt)
          : Promise.reject(new Error('提供商认证已收口')),
        notify: (event) => {
          if (acceptingEvents) bridge.providerAuthUi.handleEvent(operation, provider.id, provider.name, authType, event)
        }
      })
    } finally {
      acceptingEvents = false
      bridge.providerAuthUi.retireDeviceCode(operation)
    }
    // A fulfilled login is a positive mutation outcome even if cancellation arrived late.
    stage = 'authenticated'
    const providers = await refreshProviderCatalogue(bridge, providerId, service, native)
    native?.assertCurrent()
    if (native) bridge.nativeProviderCatalogue = providers
    bridge.providerAuthUi.setState({
      operationId: operation.id,
      providerId: provider.id,
      providerName: provider.name,
      authType,
      phase: 'success',
      message: '认证成功，Pi 模型列表已重新加载。',
      startedAt: bridge.providerAuthUi.getState()?.startedAt ?? Date.now()
    })
    return providers
  } catch (error) {
    const { message, cancelled } = describeLoginFailure(error, {
      native: !!native, stage, aborted: signal.aborted
    })
    try { native?.assertCurrent() } catch { throw new Error(message) }
    const current = bridge.providerAuthUi.getState()
    bridge.providerAuthUi.setState({
      operationId: operation.id,
      providerId: current?.operationId === operation.id ? current.providerId : providerId.trim(),
      providerName: current?.operationId === operation.id ? current.providerName : providerId.trim(),
      authType,
      phase: cancelled ? 'cancelled' : 'error',
      message,
      startedAt: current?.operationId === operation.id ? current.startedAt : Date.now()
    })
    throw new Error(message)
  } finally {
    bridge.pendingRequests.clearProviderAuthUiRequests(operation.id)
    if (bridge.providerAuthOperation === operation) bridge.providerAuthOperation = null
    bridge.providerMutationInFlight = false
    bridge.nativeAuthObserver?.()
  }
}

export async function logoutModelProvider(bridge: ProvidersPort, providerId: string,
  native?: NativeProviderOperation
): Promise<ModelProviderInfo[]> {
  native?.assertCurrent()
  bridge.beginProviderMutation()
  const operation: ProviderAuthOperation | undefined = native ? { id: native.operationId, controller: new AbortController() } : undefined
  if (operation) bridge.providerAuthOperation = operation
  let loggedOut = false
  try {
    if (operation) native!.register(operation)
    native?.assertCurrent()
    const service = bridge.authService()
    bridge.nativeProviderCatalogue = null
    await service.logout(providerId)
    loggedOut = true
    const providers = await refreshProviderCatalogue(bridge, providerId, service, native)
    native?.assertCurrent()
    if (native) bridge.nativeProviderCatalogue = providers
    bridge.providerAuthUi.setState(null)
    return providers
  } catch (error) {
    if (!loggedOut) throw error
    throw new Error(`已登出，但后续刷新失败：${error instanceof Error ? error.message : String(error)}`)
  } finally {
    if (operation && bridge.providerAuthOperation === operation) bridge.providerAuthOperation = null
    bridge.nativeAuthObserver?.()
    bridge.providerMutationInFlight = false
  }
}

/** Persist a custom Pi provider and restart idle retained backends to load it. */
export async function addModelProvider(bridge: ProvidersPort, input: AddModelProviderInput): Promise<ModelOption[]> {
  bridge.beginProviderMutation()
  try {
    try {
      await bridge.configStore().addProvider(input)
    } finally {
      // Pi may commit credentials before metadata publication fails. Retire
      // outer reuse too; the old Promise still settles without clearing a new read.
      if (bridge.subagentModelsRead) bridge.subagentModelsRead.stale = true
      bridge.subagentModelsRead = null
      bridge.authService().invalidate()
    }
    return await bridge.reloadBackendsAfterProviderMutation(input.providerId)
  } finally {
    bridge.providerMutationInFlight = false
  }
}
