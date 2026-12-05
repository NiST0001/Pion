import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../../src/main/agent/backend-pool'
import { newBackendCapabilityState } from '../../../../src/main/agent/capability-state'
import type { BackendRecord } from '../../../../src/main/agent/types'

const model = { provider: 'fixture', id: 'exact', api: 'fixture-api', reasoning: true }
const choice = { provider: model.provider, id: model.id, transport: model.api }
function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}
function harness() {
  const pool = new BackendPool()
  const create = (key: string) => {
    const target = { cwd: '/fixture/project', sessionPath: `/fixture/${key}.jsonl`, sessionId: key }
    const state = { sessionFile: target.sessionPath, sessionId: key, model: { ...model }, thinkingLevel: 'low', isStreaming: false, isCompacting: false, pendingMessageCount: 0 }
    const client = { getState: vi.fn(async () => state), getAvailableModels: vi.fn(async () => [model]),
      getAvailableThinkingLevels: vi.fn(async () => ['low', 'high']),
      setModel: vi.fn(async () => undefined), setThinkingLevel: vi.fn(async (level: string) => { state.thinkingLevel = level }) }
    const capability = { ...newBackendCapabilityState(1), state: 'applied', appliedRevision: 1 }
    const backend = { key, cwd: target.cwd, sessionPath: target.sessionPath, phase: 'running', client, capability,
      liveState: { backendId: `backend-${key}` }, pendingRunIds: [], localFollowUps: [] }
    pool.add(backend as unknown as BackendRecord)
    return { target, state, client, backend }
  }
  const a = create('A'), b = create('B')
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, activeKey: 'B', activeCwd: b.target.cwd, activeSessionPath: b.target.sessionPath,
    win: { isDestroyed: () => false, webContents: { id: 1, isDestroyed: () => false, mainFrame: {} } },
    sessionSelectionGeneration: 1, getProjectTrust: vi.fn(() => ({ decision: 'trusted' })),
    capabilityHasPendingInteraction: vi.fn(() => false), scheduleCapabilityApplications: vi.fn(),
    refresh: vi.fn(async () => {}), revokeComputerUseAgent: vi.fn(),
    sessionModelPreferences: { setSessionModel: vi.fn(async () => {}) },
    ensureActiveBackend: vi.fn(() => { throw new Error('unexpected startup') }),
    authService: vi.fn(() => { throw new Error('unexpected authentication factory') }),
    getModelProviders: vi.fn(() => { throw new Error('unexpected auth metadata') }),
    getSubagentModels: vi.fn(() => { throw new Error('unexpected auth catalogue') })
  })
  return { bridge, a, b, pool, lease: () => bridge.captureNativeModelControl(a.target, () => {})!,
    activateA: () => { bridge.activeKey = 'A'; bridge.activeSessionPath = a.target.sessionPath } }
}

describe('native existing model control composition lease', () => {
  it('reads background A through its actual client and publishes an unfiltered public snapshot', async () => {
    const h = harness()
    expect(h.bridge.readNativeExistingSubagentModels()).toBeNull()
    expect(await h.lease().read()).toEqual({ models: [{ ...choice, reasoning: true }], selected: choice, thinkingLevels: ['low', 'high'], thinking: 'low' })
    const snapshot = h.bridge.readNativeExistingSubagentModels()!
    snapshot[0].id = 'mutated'
    expect(h.bridge.readNativeExistingSubagentModels()).toEqual([{ provider: 'fixture', id: 'exact' }])
    expect(h.b.client.getState).not.toHaveBeenCalled()
    expect(h.bridge.activeKey).toBe('B')
    for (const spy of [h.bridge.ensureActiveBackend, h.bridge.authService, h.bridge.getModelProviders, h.bridge.getSubagentModels]) expect(spy).not.toHaveBeenCalled()
  })
  it.each(['主力模型', 'Real SDK name'])('preserves SDK display name %s for native model cards and name search', async name => {
    const h = harness()
    h.a.client.getAvailableModels.mockImplementationOnce(async () => [{ ...model, name }])
    expect(await h.lease().read()).toMatchObject({ models: [{ ...choice, name }] })
    expect(h.b.client.getState).not.toHaveBeenCalled()
  })
  it('omits invalid optional names while retaining exact available runtime identities', async () => {
    for (const name of ['', 'x'.repeat(257), 'bad\0name', 'bad\u0085name', 42]) {
      const h = harness()
      h.a.client.getAvailableModels.mockImplementationOnce(async () => [{ ...model, name }])
      const snapshot = await h.lease().read()
      expect(snapshot.models).toEqual([{ ...choice, reasoning: true }])
    }
  })
  it('preserves an unavailable selected identity and allows a different actual runtime choice', async () => {
    const h = harness(); h.activateA()
    h.a.state.model = { ...model, id: 'retired-model' }
    const lease = h.lease()
    expect(await lease.read()).toMatchObject({ selected: { ...choice, id: 'retired-model' }, models: [{ ...choice, reasoning: true }] })
    await expect(lease.setModel({ ...choice, id: 'retired-model' })).rejects.toThrow('unavailable')
    h.a.client.setModel.mockImplementationOnce(async () => { h.a.state.model = { ...model } })
    await lease.setModel(choice)
    expect(h.a.client.setModel).toHaveBeenCalledExactlyOnceWith(model.provider, model.id)
  })
  it('preserves a confirmed mutation when preference persistence and optional refresh fail', async () => {
    const h = harness(); h.activateA()
    h.bridge.setCapabilityPreferenceError = vi.fn()
    h.bridge.sessionModelPreferences.setSessionModel.mockRejectedValueOnce(new Error('settings unavailable'))
    h.bridge.refresh.mockRejectedValueOnce(new Error('optional refresh failed'))
    await expect(h.lease().setModel(choice)).resolves.toBeUndefined()
    expect(h.a.client.setModel).toHaveBeenCalledExactlyOnceWith(model.provider, model.id)
    expect(h.bridge.setCapabilityPreferenceError).toHaveBeenCalledTimes(2)
    expect(h.a.backend.capability.quarantined).not.toBe(true)
  })
  it('reads task scope only from accepted cached session and separate display/usage facts', () => {
    const h = harness()
    expect(h.bridge.cachedNativeTaskScope(h.a.target, () => {})).toBeNull()
    Object.assign(h.a.backend.liveState, { revision: 9 })
    Object.assign(h.a.backend, { usageBackendId: 'usage-A' })
    Object.assign(h.bridge, { historyRevision: 3, sessionInfoSnapshots: new WeakMap([[h.a.backend, {
      client: h.a.client, cwd: h.a.target.cwd, capability: h.a.backend.capability,
      capabilityEpoch: h.a.backend.capability.epoch, revision: 3, sessionPath: h.a.target.sessionPath,
      info: { sessionFile: h.a.target.sessionPath, sessionId: 'A' }
    }]]) })
    expect(h.bridge.cachedNativeTaskScope(h.a.target, () => {})).toEqual({
      cwd: h.a.target.cwd, sessionPath: h.a.target.sessionPath, sessionId: 'A', backendId: 'backend-A', usageBackendId: 'usage-A', revision: 9
    })
    expect(h.bridge.cachedNativeTaskScope({ ...h.a.target, sessionId: 'wrong' }, () => {})).toBeNull()
    Reflect.deleteProperty(h.a.backend, 'usageBackendId')
    expect(h.bridge.cachedNativeTaskScope(h.a.target, () => {})).not.toHaveProperty('usageBackendId')
    h.bridge.historyRevision = 4
    expect(h.bridge.cachedNativeTaskScope(h.a.target, () => {})).toBeNull()
    h.bridge.historyRevision = 3
    h.a.backend.capability.epoch = {}
    expect(h.bridge.cachedNativeTaskScope(h.a.target, () => {})).toBeNull()
    expect(h.a.client.getState).not.toHaveBeenCalled()
    expect(h.b.client.getState).not.toHaveBeenCalled()
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
  })
  it('rejects inactive setters without swapping active backend', () => {
    const h = harness(), lease = h.lease()
    expect(() => lease.setModel(choice)).toThrow('Inactive')
    expect(() => lease.setThinking('high')).toThrow('Inactive')
    expect(h.a.client.setModel).not.toHaveBeenCalled()
    expect(h.bridge.activeKey).toBe('B')
  })
  it('rejects incomplete and mismatched real session identity', async () => {
    const h = harness()
    expect(() => h.bridge.captureNativeModelControl({ ...h.a.target, sessionId: null }, () => {})).toThrow('incomplete')
    await expect(h.bridge.captureNativeModelControl({ ...h.a.target, sessionId: 'wrong' }, () => {})!.read()).rejects.toThrow('unverified')
  })
  it.each(['client', 'owner', 'epoch', 'pool', 'quarantine', 'context'] as const)('rejects late metadata after %s retirement', async change => {
    const h = harness(), wait = deferred<typeof h.a.state>()
    let current = true
    const lease = h.bridge.captureNativeModelControl(h.a.target, () => { if (!current) throw new Error('retired context') })!
    h.a.client.getState.mockReturnValueOnce(wait.promise)
    const pending = lease.read()
    if (change === 'client') h.a.backend.client = { ...h.a.client }
    if (change === 'owner') h.bridge.win = { ...h.bridge.win }
    if (change === 'epoch') h.a.backend.capability.epoch = {}
    if (change === 'pool') h.bridge.backendPool = new BackendPool()
    if (change === 'quarantine') h.a.backend.capability.quarantined = true
    if (change === 'context') current = false
    wait.resolve(h.a.state)
    await expect(pending).rejects.toThrow()
    expect(h.a.client.getAvailableModels).not.toHaveBeenCalled()
  })
  it('sets the exact model through capability control, revokes Cua and persists only verified identity', async () => {
    const h = harness(); h.activateA()
    await h.lease().setModel(choice)
    expect(h.a.client.setModel).toHaveBeenCalledExactlyOnceWith('fixture', 'exact')
    expect(h.bridge.revokeComputerUseAgent).toHaveBeenCalledTimes(1)
    expect(h.bridge.sessionModelPreferences.setSessionModel).toHaveBeenCalledExactlyOnceWith(h.a.target.sessionPath, { provider: 'fixture', modelId: 'exact' })
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
  })
  it('rejects transport substitution and unsupported thinking before dispatch', async () => {
    const h = harness(); h.activateA()
    await expect(h.lease().setModel({ ...choice, transport: 'other' })).rejects.toThrow('transport')
    await expect(h.lease().setThinking('max')).rejects.toThrow('unavailable')
    expect(h.a.client.setModel).not.toHaveBeenCalled()
    expect(h.a.client.setThinkingLevel).not.toHaveBeenCalled()
  })
  it('retains actual pending through preflight, original RPC and persistence', async () => {
    const h = harness(); h.activateA()
    const rpc = deferred<undefined>(), saved = deferred<void>()
    h.a.client.setModel.mockReturnValueOnce(rpc.promise)
    h.bridge.sessionModelPreferences.setSessionModel.mockReturnValueOnce(saved.promise)
    const lease = h.lease(), pending = lease.setModel(choice)
    expect(h.a.backend as any).toHaveProperty('controlDispatchPromises')
    expect(() => lease.setThinking('high')).toThrow('idle')
    for (let i = 0; i < 20; i++) await Promise.resolve()
    expect(h.a.client.setModel).toHaveBeenCalledTimes(1)
    rpc.resolve(undefined)
    for (let i = 0; i < 20; i++) await Promise.resolve()
    expect((h.a.backend as any).controlDispatchPromises.size).toBe(1)
    saved.resolve(); await pending
    expect((h.a.backend as any).controlDispatchPromises.size).toBe(0)
  })
  it('isolates unknown RPC rejection while retaining its original failure', async () => {
    const h = harness(); h.activateA()
    const error = new Error('delivery unknown')
    h.a.client.setModel.mockRejectedValueOnce(error)
    await expect(h.lease().setModel(choice)).rejects.toBe(error)
    expect(h.a.backend.capability.quarantined).toBe(true)
    expect(h.bridge.sessionModelPreferences.setSessionModel).not.toHaveBeenCalled()
  })
  it('rejects metadata without actual transport evidence and retires cached snapshots with their client', async () => {
    const h = harness(), lease = h.lease()
    await lease.read()
    h.a.backend.client = { ...h.a.client }
    expect(h.bridge.readNativeExistingSubagentModels()).toBeNull()
    const other = harness()
    other.a.client.getAvailableModels.mockResolvedValueOnce([{ provider: 'fixture', id: 'exact', reasoning: true } as typeof model])
    await expect(other.lease().read()).rejects.toThrow('identity')
  })
  it('rejects A to B to A selection changes before dispatch', async () => {
    const h = harness(); h.activateA()
    const wait = deferred<typeof h.a.state>()
    h.a.client.getState.mockReturnValueOnce(wait.promise)
    const pending = h.lease().setModel(choice)
    await Promise.resolve()
    h.bridge.sessionSelectionGeneration += 2
    wait.resolve(h.a.state)
    await expect(pending).rejects.toThrow('Inactive')
    expect(h.a.client.setModel).not.toHaveBeenCalled()
  })
  it('quarantines a model receipt whose actual transport differs, without saving the requested identity', async () => {
    const h = harness(); h.activateA()
    h.a.client.setModel.mockImplementationOnce(async () => { h.a.state.model = { ...model, api: 'other' } })
    await expect(h.lease().setModel(choice)).rejects.toThrow('receipt mismatch')
    expect(h.a.backend.capability.quarantined).toBe(true)
    expect(h.bridge.sessionModelPreferences.setSessionModel).not.toHaveBeenCalled()
  })
  it('keeps FIFO wakeup behind the full original control and save Promise', async () => {
    const h = harness(); h.activateA()
    const rpc = deferred<undefined>()
    h.a.client.setModel.mockReturnValueOnce(rpc.promise)
    h.bridge.dispatchNextLocalFollowUp = vi.fn()
    const pending = h.lease().setModel(choice)
    for (let i = 0; i < 20; i++) await Promise.resolve()
    ;(h.a.backend as any).queueAutoReady = true
    expect(h.bridge.dispatchNextLocalFollowUp).not.toHaveBeenCalled()
    rpc.resolve(undefined); await pending
    expect(h.bridge.dispatchNextLocalFollowUp).toHaveBeenCalledExactlyOnceWith(h.a.backend)
  })
  it('sets supported thinking and rejects busy or queued work', async () => {
    const h = harness(); h.activateA()
    await h.lease().setThinking('high')
    expect(h.a.state.thinkingLevel).toBe('high')
    ;(h.a.backend as any).pendingRunIds = ['queued']
    expect(() => h.lease().setThinking('low')).toThrow('idle')
    expect(h.a.client.setThinkingLevel).toHaveBeenCalledTimes(1)
  })
})
