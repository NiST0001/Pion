import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import type { ModelRuntime } from '@earendil-works/pi-coding-agent'
import { ProviderAuthService, type ProviderLoginInteraction } from '../../../src/main/provider-auth'
import { ProviderConfigStore } from '../../../src/main/provider-config'
import { RunStore } from '../../../src/main/run-store'
import type { ModelProviderInfo } from '../../../src/shared/types'
import type { BackendRecord } from '../../../src/main/agent/types'
import { BackendPool } from '../../../src/main/agent/backend-pool'

const roots: string[] = []

const provider: ModelProviderInfo = {
  id: 'openai',
  name: 'OpenAI',
  modelCount: 3,
  configured: false,
  authMethods: [{
    type: 'api_key',
    name: 'OpenAI API key',
    interactive: true
  }]
}

const oauthProvider: ModelProviderInfo = {
  ...provider,
  authMethods: [{ type: 'oauth', name: 'OpenAI OAuth', interactive: true }]
}

async function nativeBridge(service: Partial<ProviderAuthService>) {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-auth-'))
  roots.push(root)
  const host = { nativeProviderAuth: true } as NonNullable<ConstructorParameters<typeof AgentBridge>[5]>
  const bridge = new AgentBridge(new RunStore(join(root, 'runs.json')), undefined,
    new ProviderConfigStore(join(root, 'agent')), service as ProviderAuthService, undefined, host)
  bridge.bind({ isDestroyed: () => false, webContents: { id: 73, mainFrame: { detached: false }, isDestroyed: () => false, send: vi.fn() } })
  return bridge
}

afterEach(async () => {
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

describe('AgentBridge provider authentication', () => {
  it.each(['prompt', 'steering', 'control', 'completion', 'checkpoint-create', 'checkpoint-refresh', 'queue', 'interaction', 'run'])
  ('keeps unrelated actual %s receipts while changing provider credentials', async (kind) => {
    const root = await mkdtemp(join(tmpdir(), 'pion-provider-idle-'))
    roots.push(root)
    const service = { logout: vi.fn(), invalidate: vi.fn(), listProviders: vi.fn().mockResolvedValue([]) } as unknown as ProviderAuthService
    const bridge = new AgentBridge(new RunStore(join(root, 'runs.json')), undefined,
      new ProviderConfigStore(join(root, 'agent')), service)
    const backend = { key: 'retained', cwd: root, client: {}, phase: 'running', busy: false, compacting: false,
      pendingRunIds: [], startPromise: Promise.resolve() } as unknown as BackendRecord
    const pending = new Promise<void>(() => undefined)
    if (kind === 'prompt') backend.promptDispatch = { promise: pending, runId: 'in-flight' }
    if (kind === 'steering') backend.steeringDispatchPromises = new Set([pending])
    if (kind === 'control') backend.controlDispatchPromises = new Set([pending])
    if (kind === 'completion') backend.runCompletionPromise = pending
    if (kind === 'checkpoint-create') backend.checkpointCreatePromise = pending
    if (kind === 'checkpoint-refresh') backend.checkpointRefreshPromise = pending.then(() => null)
    if (kind === 'queue') backend.localFollowUps = [{ runId: 'unsent', text: 'unsent', images: [] }]
    if (kind === 'run') backend.activeRunId = 'still-running'
    const internals = bridge as unknown as { backendPool: BackendPool; capabilityHasPendingInteraction(backend: BackendRecord): boolean }
    internals.backendPool.add(backend)
    if (kind === 'interaction') vi.spyOn(internals, 'capabilityHasPendingInteraction').mockReturnValue(true)
    await expect(bridge.logoutModelProvider('openai')).resolves.toEqual([])
    expect(service.logout).toHaveBeenCalledOnce()
    expect(internals.backendPool.get('retained')).toBe(backend)
    expect((bridge as unknown as { providerMutationInFlight: boolean }).providerMutationInFlight).toBe(false)
  })

  it('reads the independent SDK directory without a backend and rejects wrong or replaced owners', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-subagent-models-'))
    roots.push(root)
    let resolve!: (models: { provider: string; id: string }[]) => void
    const pending = new Promise<{ provider: string; id: string }[]>((done) => { resolve = done })
    const listAvailableModels = vi.fn().mockResolvedValueOnce([{ provider: 'hidden', id: 'child' }]).mockReturnValueOnce(pending)
    const service = { listAvailableModels, refreshForRead: vi.fn(), invalidate: vi.fn(), login: vi.fn(), listProviders: vi.fn() } as unknown as ProviderAuthService
    const bridge = new AgentBridge(new RunStore(join(root, 'runs.json')), undefined,
      new ProviderConfigStore(join(root, 'agent')), service)
    const window = () => ({ webContents: { id: 73, mainFrame: { detached: false }, send: vi.fn(), isDestroyed: () => false }, isDestroyed: () => false })
    const first = window()
    bridge.bind(first)
    await expect(bridge.getSubagentModels(99)).rejects.toThrow('所属主窗口')
    expect(listAvailableModels).not.toHaveBeenCalled()
    await expect(bridge.getSubagentModels(73)).resolves.toEqual([{ provider: 'hidden', id: 'child' }])
    const late = bridge.getSubagentModels(73)
    bridge.bind(window())
    resolve([{ provider: 'old', id: 'late' }])
    await expect(late).rejects.toThrow('所属主窗口')
    expect(service.login).not.toHaveBeenCalled()
    expect(service.listProviders).not.toHaveBeenCalled()
  })

  it('shares actual SDK initialization across both read entries and owner replacement, then refreshes settled metadata', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-subagent-model-slot-'))
    roots.push(root)
    const runtime = { getAvailableSnapshot: () => [], getProviders: () => [], listCredentials: async () => [] } as unknown as ModelRuntime
    let resolve!: (runtime: ModelRuntime) => void
    const pending = new Promise<ModelRuntime>((done) => { resolve = done })
    const createRuntime = vi.fn().mockReturnValueOnce(pending).mockResolvedValue(runtime)
    const service = new ProviderAuthService(createRuntime)
    const available = vi.spyOn(service, 'listAvailableModels')
    const bridge = new AgentBridge(new RunStore(join(root, 'runs.json')), undefined,
      new ProviderConfigStore(join(root, 'agent')), service)
    const window = () => ({ webContents: { id: 73, mainFrame: { detached: false }, send: vi.fn(), isDestroyed: () => false }, isDestroyed: () => false })
    bridge.bind(window())
    const old = bridge.getSubagentModels(73)
    const stale = expect(old).rejects.toThrow('所属主窗口')
    const providers = bridge.getModelProviders()
    bridge.bind(window())
    const current = bridge.getSubagentModels(73)
    expect(available).toHaveBeenCalledOnce()
    expect(createRuntime).toHaveBeenCalledOnce()
    resolve(runtime)
    await stale
    await expect(current).resolves.toEqual([])
    await expect(providers).resolves.toEqual([])
    const refreshedProviders = bridge.getModelProviders()
    const refreshedModels = bridge.getSubagentModels(73)
    expect(createRuntime).toHaveBeenCalledTimes(2)
    await Promise.all([refreshedProviders, refreshedModels])
    await bridge.getSubagentModels(73)
    expect(createRuntime).toHaveBeenCalledTimes(3)
    expect(available).toHaveBeenCalledTimes(3)
  })

  it('retires pending outer directory reuse after a partially failed provider addition without clearing a new shared read', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-provider-partial-'))
    roots.push(root)
    const store = new ProviderConfigStore(join(root, 'agent'))
    vi.spyOn(store, 'addProvider').mockRejectedValue(new Error('Pi 已保存凭据，但 models.json 写入失败'))
    let resolveOld!: (runtime: ModelRuntime) => void, resolveCurrent!: (runtime: ModelRuntime) => void
    const createRuntime = vi.fn()
      .mockReturnValueOnce(new Promise<ModelRuntime>(resolve => { resolveOld = resolve }))
      .mockReturnValueOnce(new Promise<ModelRuntime>(resolve => { resolveCurrent = resolve }))
    const service = new ProviderAuthService(createRuntime)
    const invalidate = vi.spyOn(service, 'invalidate')
    const available = vi.spyOn(service, 'listAvailableModels')
    const bridge = new AgentBridge(new RunStore(join(root, 'runs.json')), undefined, store, service)
    bridge.bind({ webContents: { id: 73, mainFrame: { detached: false }, send: vi.fn(), isDestroyed: () => false }, isDestroyed: () => false })
    const stale = expect(bridge.getSubagentModels(73)).rejects.toThrow('模型目录已失效')
    const reload = vi.spyOn(bridge as unknown as { reloadBackendsAfterProviderMutation(): Promise<[]> }, 'reloadBackendsAfterProviderMutation')
    await expect(bridge.addModelProvider({} as Parameters<AgentBridge['addModelProvider']>[0]))
      .rejects.toThrow('Pi 已保存凭据')
    expect(invalidate).toHaveBeenCalledOnce()
    expect(reload).not.toHaveBeenCalled()
    expect((bridge as unknown as { providerMutationInFlight: boolean }).providerMutationInFlight).toBe(false)
    const current = bridge.getSubagentModels(73)
    const shared = bridge.getSubagentModels(73)
    expect(createRuntime).toHaveBeenCalledTimes(2)
    resolveOld({ getAvailableSnapshot: () => [{ provider: 'old', id: 'stale' }] } as unknown as ModelRuntime)
    await stale
    const stillShared = bridge.getSubagentModels(73)
    expect(available).toHaveBeenCalledTimes(2)
    resolveCurrent({ getAvailableSnapshot: () => [{ provider: 'new', id: 'current' }] } as unknown as ModelRuntime)
    for (const models of await Promise.all([current, shared, stillShared])) expect(models).toEqual([{ provider: 'new', id: 'current' }])
  })

  it.each(['preflight', 'final owner guard'])('blocks native login cancelled at %s', async (stage) => {
    let finishRead!: (providers: ModelProviderInfo[]) => void
    const preflight = new Promise<ModelProviderInfo[]>(resolve => { finishRead = resolve })
    const login = vi.fn()
    const bridge = await nativeBridge({ listProviders: vi.fn(() => preflight), login })
    let startingObserved = false
    const port = bridge.captureNativeProviderAuthPort(() => {
      if (stage === 'final owner guard' && startingObserved && bridge.getModelProviderAuthState()?.phase === 'starting') {
        bridge.cancelModelProviderAuth()
      }
    }, () => { startingObserved = bridge.getModelProviderAuthState()?.phase === 'starting' })
    const result = port.begin('login', 'openai', 'oauth', 'login-id', () => undefined)
    const cancelled = expect(result).rejects.toThrow('未启动登录')
    if (stage === 'preflight') {
      bridge.cancelModelProviderAuth()
      expect(port.getCurrentOperation()?.controller.signal.aborted).toBe(true)
    }
    finishRead([oauthProvider])
    await cancelled
    expect(login).not.toHaveBeenCalled()
    expect(port.getCurrentOperation()).toBeNull()
    expect(port.readProviders()).toBeNull()
  })

  it.each(['login', 'logout'] as const)('uses the post-%s read even when cancellation follows mutation completion', async (kind) => {
    let finishRead!: (providers: ModelProviderInfo[]) => void
    let reading!: () => void
    const readingPostMutation = new Promise<void>(resolve => { reading = resolve })
    const postMutation = new Promise<ModelProviderInfo[]>(resolve => { finishRead = resolve })
    const listProviders = vi.fn(async () => [oauthProvider])
    if (kind === 'login') listProviders.mockResolvedValueOnce([oauthProvider])
    listProviders.mockImplementationOnce(() => { reading(); return postMutation })
    const bridge: AgentBridge = await nativeBridge({ listProviders, login: async () => {
      // The Bridge observes an aborted signal alongside a positive service result.
      bridge.cancelModelProviderAuth()
    }, logout: async () => {} })
    const port = bridge.captureNativeProviderAuthPort(() => undefined, () => undefined)
    const result = port.begin(kind, 'openai', 'oauth', 'mutation-id', () => undefined)
    await Promise.race([readingPostMutation, result])
    if (kind === 'logout') bridge.cancelModelProviderAuth()
    expect(port.readProviders()).toBeNull()
    finishRead([{ ...oauthProvider, id: 'fresh' }])
    await expect(result).resolves.toBeUndefined()
    expect(port.readProviders()?.map(item => item.id)).toEqual(['fresh'])
    expect(bridge.getModelProviderAuthState()?.phase ?? null).toBe(kind === 'login' ? 'success' : null)
  })

  it('retires the real device event receipt as soon as login settles, even while refresh is still pending', async () => {
    let interaction!: ProviderLoginInteraction
    let settle!: () => void
    let finishRead!: (providers: ModelProviderInfo[]) => void
    let started!: () => void
    let refreshing!: () => void
    const loginStarted = new Promise<void>(resolve => { started = resolve })
    const refreshStarted = new Promise<void>(resolve => { refreshing = resolve })
    const login = new Promise<void>(resolve => { settle = resolve })
    const refresh = new Promise<ModelProviderInfo[]>(resolve => { finishRead = resolve })
    const bridge = await nativeBridge({
      listProviders: vi.fn().mockResolvedValueOnce([oauthProvider]).mockImplementationOnce(() => { refreshing(); return refresh }),
      login: async (_provider, _type, original) => { interaction = original; started(); await login }
    })
    const port = bridge.captureNativeProviderAuthPort(() => undefined, () => undefined)
    const binding: Parameters<Parameters<typeof port.begin>[4]>[0][] = []
    const completion = port.begin('login', 'openai', 'oauth', 'login-id', actual => binding.push(actual))
    await Promise.race([loginStarted, completion])
    const { ui, operation } = binding[0]
    const event = { type: 'device_code', verificationUri: 'https://example.invalid/device', userCode: 'Ab12-Cd34' } as const
    interaction.notify(event)
    expect(ui.getDeviceCodeReceipt(operation)?.userCode).toBe(event.userCode)
    expect(bridge.getModelProviderAuthState()).not.toHaveProperty('userCode')
    settle()
    await Promise.race([refreshStarted, completion])
    expect(port.getCurrentOperation()).toBe(operation)
    expect(ui.getDeviceCodeReceipt(operation)).toBeNull()
    interaction.notify(event)
    expect(ui.getDeviceCodeReceipt(operation)).toBeNull()
    finishRead([oauthProvider])
    await completion
  })

  it('keeps confirmed logout distinct from a refresh rejected by owner retirement', async () => {
    let retired = false
    const logout = vi.fn(async () => {})
    const bridge = await nativeBridge({ logout, listProviders: async () => {
      retired = true
      return [oauthProvider]
    } })
    const port = bridge.captureNativeProviderAuthPort(() => {
      if (retired) throw new Error('owner retired')
    }, () => undefined)
    await expect(port.begin('logout', 'openai', 'oauth', 'logout-id', () => undefined))
      .rejects.toThrow('已登出，但后续刷新失败：owner retired')
    expect(logout).toHaveBeenCalledOnce()
    const currentPort = bridge.captureNativeProviderAuthPort(() => undefined, () => undefined)
    expect(currentPort.readProviders()).toBeNull()
  })

  it('keeps the lower authentication cancellation warning about credentials already saved', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-provider-cancelled-'))
    roots.push(root)
    const warning = '登录已取消；凭据可能已保存，请刷新提供商状态确认'
    const service = { listProviders: vi.fn(async () => [provider]),
      login: vi.fn(async () => { throw new Error(warning) }), invalidate: vi.fn() } as unknown as ProviderAuthService
    const bridge = new AgentBridge(new RunStore(join(root, 'runs.json')), undefined,
      new ProviderConfigStore(join(root, 'agent')), service)
    await expect(bridge.loginModelProvider('openai', 'api_key')).rejects.toThrow(warning)
    expect(bridge.getModelProviderAuthState()).toMatchObject({ phase: 'cancelled', message: warning })
  })

  it('routes Pi secret prompts through the existing extension UI queue', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-provider-auth-'))
    roots.push(root)
    let submittedSecret = ''
    const service = {
      listProviders: vi.fn(async () => [
        submittedSecret ? { ...provider, configured: true, storedCredentialType: 'api_key' as const } : provider
      ]),
      login: vi.fn(async (
        _providerId: string,
        _authType: 'api_key' | 'oauth',
        interaction: ProviderLoginInteraction
      ) => {
        interaction.notify({ type: 'progress', message: '等待密钥输入' })
        submittedSecret = await interaction.prompt({
          type: 'secret',
          message: '输入 API 密钥',
          placeholder: 'sk-...'
        })
      }),
      logout: vi.fn(async () => undefined),
      invalidate: vi.fn()
    } as unknown as ProviderAuthService
    const bridge = new AgentBridge(
      new RunStore(join(root, 'runs.json')),
      undefined,
      new ProviderConfigStore(join(root, 'agent')),
      service
    )

    const login = bridge.loginModelProvider('openai', 'api_key')
    await vi.waitFor(() => expect(bridge.getPendingExtensionUiRequests()).toHaveLength(1))
    const request = bridge.getPendingExtensionUiRequests()[0]
    expect(request).toMatchObject({
      source: 'provider-auth',
      scope: 'global',
      method: 'input',
      secret: true
    })
    expect(JSON.stringify(bridge.getModelProviderAuthState())).not.toContain('sk-secret')

    await bridge.resolveExtensionUiRequest(request.id, { value: 'sk-secret' })
    const providers = await login

    expect(submittedSecret).toBe('sk-secret')
    expect(providers[0]).toMatchObject({ configured: true, storedCredentialType: 'api_key' })
    expect(bridge.getPendingExtensionUiRequests()).toEqual([])
    expect(bridge.getModelProviderAuthState()).toMatchObject({ phase: 'success' })
    expect(JSON.stringify(bridge.getModelProviderAuthState())).not.toContain('sk-secret')
  })
})
