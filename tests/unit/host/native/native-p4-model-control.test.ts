import { PassThrough } from 'node:stream'
import { describe, expect, it, vi } from 'vitest'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import { AGENT_FRAME_BYTES } from '../../../../src/host/frame-codec'
import { serveAgentPipe } from '../../../../src/host/agent-pipe'
import { createNativeP4ModelsDomain } from '../../../../src/host/native/business/models'
import { createNativeBusinessService } from '../../../../src/host/native/business/registry'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { AGENT_HELLO, type AgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { IPC_EVENTS } from '../../../../src/shared/ipc'
import { DEFAULT_SUBAGENT_SETTINGS } from '../../../../src/shared/subagents'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../../src/main/agent/backend-pool'
import { newBackendCapabilityState } from '../../../../src/main/agent/capability-state'
import { LiveSessionProjection } from '../../../../src/main/agent/live-session-state'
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
    let emit!: (event: unknown) => void
    const client = { getState: vi.fn(async () => state), getAvailableModels: vi.fn(async () => [model]),
      getAvailableThinkingLevels: vi.fn(async () => ['low', 'high']),
      onEvent: (listener: typeof emit) => { emit = listener },
      setModel: vi.fn(async (_provider: string, _id: string) => {}),
      setThinkingLevel: vi.fn(async (level: string) => { state.thinkingLevel = level }) }
    const capability = { ...newBackendCapabilityState(1), state: 'applied', appliedRevision: 1 }
    const backend = { key, cwd: target.cwd, sessionPath: target.sessionPath, phase: 'running', client, capability,
      liveState: { backendId: `backend-${key}` }, pendingRunIds: [], localFollowUps: [] }
    pool.add(backend as unknown as BackendRecord)
    return { target, state, client, backend, emit: (event: unknown) => emit(event) }
  }
  const a = create('A'), b = create('B')
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, activeKey: 'B', activeCwd: b.target.cwd, activeSessionPath: b.target.sessionPath,
    win: { isDestroyed: () => false, webContents: { id: 1, isDestroyed: () => false, mainFrame: {} } },
    sessionSelectionGeneration: 1, getProjectTrust: vi.fn(() => ({ decision: 'trusted' })),
    capabilityHasPendingInteraction: vi.fn(() => false), scheduleCapabilityApplications: vi.fn(),
    refresh: vi.fn(async () => {}),
    sessionModelPreferences: { setSessionModel: vi.fn(async () => {}) },
    ensureActiveBackend: vi.fn(() => { throw new Error('unexpected startup') }),
    authService: vi.fn(() => { throw new Error('unexpected authentication factory') }),
    getModelProviders: vi.fn(() => { throw new Error('unexpected auth metadata') }),
    getSubagentModels: vi.fn(() => { throw new Error('unexpected auth catalogue') })
  })
  return { bridge, a, b, pool, lease: () => bridge.captureNativeModelControl(a.target, () => {})!,
    activateA: () => { bridge.activeKey = 'A'; bridge.activeSessionPath = a.target.sessionPath } }
}

/** Keep SDK request correlation and timeout behavior; replace only the child wire. */
function thinkingWire(h: ReturnType<typeof harness>) {
  const client = Object.assign(new RpcClient(), h.a.client)
  h.a.backend.client = client
  h.a.client.setThinkingLevel.mockImplementation(function (this: RpcClient, level) {
    return RpcClient.prototype.setThinkingLevel.call(this, level as Parameters<RpcClient['setThinkingLevel']>[0])
  })
  const wire = client as unknown as { process: unknown; handleLine(line: string): void; rejectPendingRequests(error: Error): void }
  type Request = { id: string; type: string; level: string }
  const entered = deferred<Request>()
  const write = vi.fn((line: string) => entered.resolve(JSON.parse(line) as Request))
  wire.process = { exitCode: null, stdin: { destroyed: false, writable: true, write } }
  const reply = (request: Request, error?: string) => {
    if (error === undefined) h.a.state.thinkingLevel = request.level
    wire.handleLine(JSON.stringify({ type: 'response', id: request.id, command: request.type, success: error === undefined, error }))
  }
  return { client, entered: entered.promise, write, reply, close: () => wire.rejectPendingRequests(new Error('fixture closed')) }
}

describe('native existing model control composition lease', () => {
  it('reads background A through its actual client and publishes an unfiltered public snapshot', async () => {
    const h = harness()
    expect(h.bridge.readNativeExistingSubagentModels()).toBeNull()
    expect(await h.lease().read()).toEqual({ models: [{ ...choice, reasoning: true }], selected: choice, thinkingLevels: ['off', 'minimal', 'low', 'medium', 'high'], thinking: 'low' })
    const snapshot = h.bridge.readNativeExistingSubagentModels()!
    snapshot[0].id = 'mutated'
    expect(h.bridge.readNativeExistingSubagentModels()).toEqual([{ provider: 'fixture', id: 'exact' }])
    expect(h.b.client.getState).not.toHaveBeenCalled()
    expect(h.bridge.activeKey).toBe('B')
    for (const spy of [h.bridge.ensureActiveBackend, h.bridge.authService, h.bridge.getModelProviders, h.bridge.getSubagentModels]) expect(spy).not.toHaveBeenCalled()
  })
  it.each(['主力模型', 'Real SDK name', 'x'.repeat(257), 'name\0suffix', 'name\u0085suffix'])('preserves nonempty SDK display names for native model cards and search %#', async name => {
    const h = harness()
    h.a.client.getAvailableModels.mockImplementationOnce(async () => [{ ...model, name }])
    expect(await h.lease().read()).toMatchObject({ models: [{ ...choice, name }] })
    expect(h.b.client.getState).not.toHaveBeenCalled()
  })
  it('omits invalid optional names while retaining exact available runtime identities', async () => {
    for (const name of ['', 42, undefined]) {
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
    const rejected = new Error('Model not found: fixture/retired-model')
    h.a.client.setModel.mockRejectedValueOnce(rejected)
    await expect(lease.setModel({ ...choice, id: 'retired-model' })).rejects.toBe(rejected)
    h.a.client.setModel.mockImplementationOnce(async () => { h.a.state.model = { ...model } })
    await lease.setModel(choice)
    expect(h.a.client.setModel.mock.calls).toEqual([[model.provider, 'retired-model'], [model.provider, model.id]])
    expect(await lease.read()).toMatchObject({ selected: choice })
  })
  it('preserves a confirmed mutation when preference persistence fails without running the legacy refresh', async () => {
    const h = harness(); h.activateA()
    h.bridge.setCapabilityPreferenceError = vi.fn()
    h.bridge.sessionModelPreferences.setSessionModel.mockRejectedValueOnce(new Error('settings unavailable'))
    await expect(h.lease().setModel(choice)).resolves.toBeUndefined()
    expect(h.a.client.setModel).toHaveBeenCalledExactlyOnceWith(model.provider, model.id)
    expect(h.bridge.setCapabilityPreferenceError).toHaveBeenCalledTimes(1)
    expect(h.bridge.refresh).not.toHaveBeenCalled()
    expect(h.a.backend.capability).not.toHaveProperty('quarantined')
  })
  it('keeps the legacy setModel refresh', async () => {
    const h = harness(); h.activateA()
    h.bridge.ensureActiveBackend.mockResolvedValueOnce(h.a.backend)
    await h.bridge.setModel(model.provider, model.id)
    expect(h.a.client.setModel).toHaveBeenCalledExactlyOnceWith(model.provider, model.id)
    expect(h.bridge.refresh).toHaveBeenCalledTimes(1)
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
  it('honors the captured native selection guard without swapping the Bridge active backend', () => {
    const h = harness()
    let current = true
    const lease = h.bridge.captureNativeModelControl(h.a.target, () => {
      if (!current) throw new Error('retired selection')
    })!
    current = false
    expect(() => lease.setModel(choice)).toThrow('retired selection')
    expect(() => lease.setThinking('high')).toThrow('retired selection')
    expect(h.a.client.setModel).not.toHaveBeenCalled()
    expect(h.a.client.setThinkingLevel).not.toHaveBeenCalled()
    expect(h.bridge.activeKey).toBe('B')
  })
  it('rejects incomplete and mismatched real session identity', async () => {
    const h = harness()
    expect(() => h.bridge.captureNativeModelControl({ ...h.a.target, sessionId: null }, () => {})).toThrow('incomplete')
    await expect(h.bridge.captureNativeModelControl({ ...h.a.target, sessionId: 'wrong' }, () => {})!.read()).rejects.toThrow('unverified')
  })
  it.each(['client', 'owner', 'epoch', 'pool', 'context'] as const)('rejects late metadata after %s retirement', async change => {
    const h = harness(), wait = deferred<typeof h.a.state>()
    let current = true
    const lease = h.bridge.captureNativeModelControl(h.a.target, () => { if (!current) throw new Error('retired context') })!
    h.a.client.getState.mockReturnValueOnce(wait.promise)
    const pending = lease.read()
    if (change === 'client') h.a.backend.client = { ...h.a.client }
    if (change === 'owner') h.bridge.win = { ...h.bridge.win }
    if (change === 'epoch') h.a.backend.capability.epoch = {}
    if (change === 'pool') h.bridge.backendPool = new BackendPool()
    if (change === 'context') current = false
    wait.resolve(h.a.state)
    await expect(pending).rejects.toThrow()
    expect(h.a.client.getAvailableModels).not.toHaveBeenCalled()
  })
  it('sets the exact model on the captured SDK and guards preference persistence', async () => {
    const h = harness(); h.activateA()
    await h.lease().setModel(choice)
    expect(h.a.client.setModel).toHaveBeenCalledExactlyOnceWith('fixture', 'exact')
    expect(h.bridge.sessionModelPreferences.setSessionModel).toHaveBeenCalledExactlyOnceWith(h.a.target.sessionPath,
      { provider: 'fixture', modelId: 'exact' }, expect.any(Function))
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
  })
  it('retains actual pending through the original SDK and preference save Promises', async () => {
    const h = harness(); h.activateA()
    const rpc = deferred<undefined>(), saved = deferred<void>(), saving = deferred<void>()
    h.a.client.setModel.mockReturnValueOnce(rpc.promise)
    h.bridge.sessionModelPreferences.setSessionModel.mockImplementationOnce(() => { saving.resolve(); return saved.promise })
    const pending = h.lease().setModel(choice)
    const controls = (h.a.backend as unknown as BackendRecord).modelControlPromises
    try {
      expect(controls?.size).toBe(1)
      rpc.resolve(undefined)
      await saving.promise
      expect(h.a.client.setModel).toHaveBeenCalledOnce()
      expect(controls?.size).toBe(1)
      saved.resolve(); await pending
      expect(controls?.size).toBe(0)
    } finally { rpc.resolve(undefined); saved.resolve(); await pending.catch(() => {}) }
  })
  it('retains the original SDK rejection and permits a new explicit action', async () => {
    const h = harness(); h.activateA()
    const error = new Error('delivery unknown')
    const lease = h.lease()
    h.a.client.setModel.mockRejectedValueOnce(error)
    await expect(lease.setModel(choice)).rejects.toBe(error)
    expect(h.a.backend.capability).not.toHaveProperty('quarantined')
    expect(h.bridge.sessionModelPreferences.setSessionModel).not.toHaveBeenCalled()
    expect(h.a.client.setModel).toHaveBeenCalledOnce()
    expect(h.a.client.getAvailableModels).not.toHaveBeenCalled()
    await lease.setModel(choice)
    expect(h.a.client.setModel).toHaveBeenCalledTimes(2)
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
  it('uses the SDK provider/id while the snapshot reports the actual transport', async () => {
    const h = harness(); h.activateA()
    h.a.client.setModel.mockImplementationOnce(async () => { h.a.state.model = { ...model, api: 'other' } })
    const lease = h.lease()
    await lease.setModel(choice)
    expect(h.a.client.setModel).toHaveBeenCalledExactlyOnceWith(choice.provider, choice.id)
    expect((await lease.read()).selected).toEqual({ ...choice, transport: 'other' })
    expect(h.a.backend.capability).not.toHaveProperty('quarantined')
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
  it('retains the original thinking error even if the detached FIFO wake-up throws', async () => {
    const h = harness(); h.activateA()
    const sdk = thinkingWire(h)
    const original = 'original thinking RPC error'
    h.bridge.dispatchNextLocalFollowUp = vi.fn(() => { throw new Error('wake-up failed') })
    const warning = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      const failure = expect(h.lease().setThinking('high')).rejects.toThrow(original)
      const request = await sdk.entered
      Object.assign(h.a.backend, { queueAutoReady: true })
      expect((h.a.backend as unknown as BackendRecord).modelControlPromises?.size).toBe(1)
      expect(h.bridge.dispatchNextLocalFollowUp).not.toHaveBeenCalled()
      sdk.reply(request, original)
      await failure
      expect(h.bridge.dispatchNextLocalFollowUp).toHaveBeenCalledExactlyOnceWith(h.a.backend)
      expect(warning).toHaveBeenCalledWith('[oneiron] native model control follow-up failed')
      expect(h.a.backend.capability).not.toHaveProperty('quarantined')
    } finally { sdk.close(); warning.mockRestore() }
  })
  it('holds the original SDK wait until its timeout without quarantining or replaying', async () => {
    const h = harness(); h.activateA()
    const sdk = thinkingWire(h)
    const lease = h.lease()
    h.bridge.dispatchNextLocalFollowUp = vi.fn()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      const failure = expect(lease.setThinking('high')).rejects.toThrow('Timeout waiting for response to set_thinking_level')
      const request = await sdk.entered
      Object.assign(h.a.backend, { queueAutoReady: true })
      sdk.reply({ ...request, id: 'req_99' }, 'unrelated negative')
      await vi.advanceTimersByTimeAsync(29_999)
      const controls = (h.a.backend as unknown as BackendRecord).modelControlPromises
      expect(controls?.size).toBe(1)
      expect(h.bridge.dispatchNextLocalFollowUp).not.toHaveBeenCalled()
      await vi.advanceTimersByTimeAsync(1)
      await failure
      expect(h.a.backend.capability).not.toHaveProperty('quarantined')
      expect(controls?.size).toBe(0)
      expect(sdk.write).toHaveBeenCalledTimes(1)
      sdk.reply(request) // A late response cannot retroactively complete the timed-out wait.
      expect(h.bridge.dispatchNextLocalFollowUp).toHaveBeenCalledExactlyOnceWith(h.a.backend)
    } finally { sdk.close(); vi.useRealTimers() }
  })
  it('routes thinking to the captured SDK during streaming, compaction and queued work', async () => {
    const h = harness(); h.activateA()
    Object.assign(h.a.state, { isStreaming: true, isCompacting: true, pendingMessageCount: 1 })
    Object.assign(h.a.backend, { busy: true, compacting: true, pendingRunIds: ['queued'] })
    h.a.client.setThinkingLevel.mockImplementationOnce(async () => { h.a.state.thinkingLevel = 'high' })
    const lease = h.lease()
    await lease.setThinking('xhigh')
    expect(h.a.client.setThinkingLevel).toHaveBeenCalledExactlyOnceWith('xhigh')
    expect((await lease.read()).thinking).toBe('high')
  })
})

function modelBusiness(bridge: ReturnType<typeof harness>['bridge']) {
  const domain = createNativeP4ModelsDomain({
    captureExisting: (target, context) => bridge.captureNativeModelControl(target, context.assertCurrent),
    readProviders: async () => null, readSubagentModels: async () => null, setProviderVisible: async () => {},
    subagents: { get: async () => DEFAULT_SUBAGENT_SETTINGS }, setSubagentSettings: async () => DEFAULT_SUBAGENT_SETTINGS
  })
  return createNativeBusinessService({ domains: [domain], ownerId: 1, assertCurrent() {}, assertTarget() {} })
}

const fixturePaths = {
  userData: '/fixture/unused', sdkAgentDir: '/fixture/unused', nodeExecutable: '/fixture/unused', runtimeEntry: '/fixture/unused'
}
async function readyAgentPeer(peer: ProfilePipePeer) {
  await peer.text(AGENT_HELLO)
  expect((await peer.next()).kind).toBe('desktop-hello')
  expect((await peer.next()).kind).toBe('desktop-selected')
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'] })
  expect((await peer.next()).kind).toBe('ready')
}

it('keeps the private pipe open through invalid levels, rejected SDK setters and a failed model projection', async () => {
  const h = harness(); h.activateA()
  const originalSetter = vi.spyOn(AgentBridge.prototype, 'setThinkingLevel')
  const business = modelBusiness(h.bridge)
  const target = { ...h.a.target, selectionRevision: 1 }
  const sdk = thinkingWire(h)
  h.a.client.getState.mockImplementationOnce(async () => ({ ...h.a.state, model: undefined as never }))
  h.a.client.getAvailableThinkingLevels.mockResolvedValueOnce(undefined as never)
  // Any legacy full refresh (including a tree push) would be a regression.
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  const server = serveAgentPipe(input, output, fixturePaths, async () => ({
    request(request: { params: { intentRevision: number } }) {
      if (request.params.intentRevision === 8) return { payload: { oversized: 'x'.repeat(AGENT_FRAME_BYTES) } }
      // Exercise synchronous pending admission and asynchronous RPC rejection.
      return business.request(JSON.stringify(request.params))
    }, retire: business.retire, shutdown: business.shutdown
  }) as never)
  void server.catch(() => {})
  const send = (id: number, operation: string, args: unknown = {}) => peer.send({ kind: 'request', id, method: 'business.request',
    params: { domain: 'models', operation, target, args, intentRevision: id } })
  const failed = (id: number) => ({ kind: 'response', id, ok: false, error: 'operation-failed' })
  const thinking = { backendId: 'backend-A', level: 'high' }
  try {
    await readyAgentPeer(peer)
    await send(1, 'snapshot')
    expect(await peer.next()).toMatchObject({ id: 1, ok: true, value: { payload: { thinkingLevels: [] } } })
    await send(2, 'setThinking', { ...thinking, level: 99 })
    expect(await peer.next()).toEqual(failed(2))
    await send(3, 'setThinking', { ...thinking, level: undefined })
    expect(await peer.next()).toEqual(failed(3))
    expect(h.a.client.setThinkingLevel).not.toHaveBeenCalled()
    await send(4, 'setThinking', thinking)
    const request = await sdk.entered
    expect(request).toEqual({ id: 'req_1', type: 'set_thinking_level', level: 'high' })
    await send(5, 'snapshot')
    expect(await peer.next()).toMatchObject({ id: 5, ok: true, value: { payload: { backendId: thinking.backendId, thinking: 'low' } } })
    await send(6, 'setThinking', thinking)
    expect(await peer.next()).toEqual(failed(6))
    expect(h.a.client.setThinkingLevel).toHaveBeenCalledExactlyOnceWith('high')
    // A matching negative can carry any message, even timeout-like text.
    sdk.reply(request, 'Timeout waiting for response to set_thinking_level')
    expect(await peer.next()).toEqual(failed(4))
    expect(h.a.backend.capability).not.toHaveProperty('quarantined')
    expect(sdk.write).toHaveBeenCalledTimes(1)
    sdk.write.mockImplementationOnce(line => sdk.reply(JSON.parse(line)))
    await send(7, 'setThinking', thinking)
    expect(await peer.next()).toMatchObject({ id: 7, ok: true, value: { payload: { backendId: thinking.backendId, thinking: 'high' } } })
    expect(h.a.client.setThinkingLevel).toHaveBeenCalledTimes(2)
    expect(originalSetter.mock.contexts).toEqual([h.bridge, h.bridge])
    expect(h.a.client.setThinkingLevel.mock.contexts).toEqual([sdk.client, sdk.client])
    expect(h.bridge.refresh).not.toHaveBeenCalled()
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
    await send(8, 'snapshot')
    expect(await peer.next()).toEqual(failed(8))
    sdk.write.mockImplementationOnce(line => sdk.reply(JSON.parse(line), `Model not found: ${choice.provider}/${choice.id}`))
    h.a.client.setModel.mockImplementationOnce(async (provider, id) => { await RpcClient.prototype.setModel.call(sdk.client, provider, id) })
    await send(9, 'setModel', { backendId: thinking.backendId, ...choice })
    expect(await peer.next()).toEqual(failed(9))
    expect(h.a.client.setModel).toHaveBeenCalledExactlyOnceWith(choice.provider, choice.id)
    expect(h.a.backend.capability).not.toHaveProperty('quarantined')
    await send(10, 'snapshot')
    expect(await peer.next()).toMatchObject({ id: 10, ok: true, value: { payload: { thinking: 'high', selected: choice } } })
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } finally {
    originalSetter.mockRestore(); sdk.close(); input.destroy(); output.destroy(); await server.catch(() => {})
  }
})

it('publishes a scoped hint for a silent model switch, even with a deep tree and over-budget live replay', async () => {
  const h = harness(); h.activateA()
  const { client, state, target, backend } = h.a
  const live = backend.liveState = new LiveSessionProjection()
  const nextModel = { ...model, id: 'next' }
  const selected = { ...choice, id: nextModel.id }
  const makeTree = (i = 0): object => ({ entry: { type: 'model_change', id: `e${i}`, parentId: i ? `e${i - 1}` : null },
    children: i < 79 ? [makeTree(i + 1)] : [] })
  const getTree = vi.fn(async () => ({ tree: [makeTree()], leafId: 'e79' }))
  Object.assign(client, { getTree })
  client.getAvailableModels.mockResolvedValue([model, nextModel])
  Object.assign(backend, { busy: false, compacting: false, modePrimed: 'build' })
  const sendEvent = vi.fn()
  Object.assign(h.bridge.win.webContents, { send: sendEvent })
  Object.assign(h.bridge, { host: { nativeScopedEvents: true }, historyRevision: 0, policyPipes: new WeakMap(),
    runStore: { metrics: vi.fn() }, yoloSessions: new Set(), listSessions: vi.fn(async () => []) })
  // The regression would invoke the actual full refresh, not a stub that hides the tree push.
  delete h.bridge.refresh
  h.bridge.attachBackendEvents(backend)
  const tree = await h.bridge.getTree()
  expect(tree).not.toBeNull()
  expect(nativeDisplayPayload({ kind: 'event', channel: IPC_EVENTS.AgentTree, value: tree })).toMatchObject({ value: { leafId: 'e79' } })
  getTree.mockClear()
  for (let i = 0; i < 80; i++) live.record({ type: 'tool_execution_start', toolCallId: `${i}-${'t'.repeat(14_000)}`, toolName: 'shell' })
  const oversized = await h.bridge.getNativeConversationState(target)
  // This peer negotiates single-frame replies, so only the wire encoder drops replay.
  const projected = nativeDisplayPayload({ kind: 'event', channel: IPC_EVENTS.AgentState, value: oversized })
  expect(Buffer.byteLength(JSON.stringify(projected))).toBeGreaterThan(AGENT_FRAME_BYTES)
  client.setModel.mockImplementationOnce(async () => { state.model = nextModel })
  client.setThinkingLevel.mockImplementationOnce(async level => {
    state.thinkingLevel = level
    h.a.emit({ type: 'thinking_level_changed', level })
  })

  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const business = modelBusiness(h.bridge)
  const server = serveAgentPipe(input, output, fixturePaths, async (_paths, publish) => {
    sendEvent.mockImplementation(publish)
    return {
      async request(request: AgentRequest) {
        return request.method === 'session.state' ? h.bridge.getNativeConversationState(target)
          : business.request(JSON.stringify(request.params))
      }, retire: business.retire, shutdown: business.shutdown
    } as never
  })
  void server.catch(() => {})
  const apply = (id: number, operation: string, args: object) => peer.send({ kind: 'request', id, method: 'business.request',
    params: { domain: 'models', operation, target: { ...target, selectionRevision: 1 }, args: { backendId: live.backendId, ...args }, intentRevision: id } })
  const readState = (id: number) => peer.send({ kind: 'request', id, method: 'session.state', params: null })
  const hint = (sequence: number, type: string) => ({ kind: 'event', sequence, channel: IPC_EVENTS.AgentEvent,
    value: { type: 'entry_appended', entry: { type }, _pionLive: live.metadata(target.cwd, target.sessionPath) } })
  try {
    await readyAgentPeer(peer)
    const beforeSwitchRevision = live.revision
    const beforeSwitchReads = client.getState.mock.calls.length
    await apply(1, 'setModel', selected)
    expect(await peer.next()).toEqual(hint(1, 'model_change'))
    expect(live.revision).toBe(beforeSwitchRevision + 1)
    expect(await peer.next()).toMatchObject({ id: 1, ok: true, value: { payload: { selected, thinking: 'low' } } })
    // One post-setter snapshot, with no speculative read before mutation.
    expect(client.getState).toHaveBeenCalledTimes(beforeSwitchReads + 1)
    expect(client.getAvailableModels).toHaveBeenCalledOnce()
    expect(getTree).not.toHaveBeenCalled()
    await readState(2)
    expect(await peer.next()).toMatchObject({ id: 2, ok: true, value: { modelId: nextModel.id, nativeControls: { selected },
      liveState: { ...live.metadata(target.cwd, target.sessionPath), events: [], truncated: true } } })
    await apply(3, 'setThinking', { level: 'high' })
    expect(await peer.next()).toEqual(hint(2, 'thinking_level_change'))
    expect(await peer.next()).toMatchObject({ id: 3, ok: true, value: { payload: { selected, thinking: 'high' } } })
    const beforeRead = client.getState.mock.calls.length
    await readState(4)
    expect(await peer.next()).toMatchObject({ id: 4, ok: true, value: { thinkingLevel: 'high', nativeControls: { selected, thinking: 'high' },
      liveState: { ...live.metadata(target.cwd, target.sessionPath), events: [], truncated: true } } })
    expect(client.getState).toHaveBeenCalledTimes(beforeRead + 1)
    expect(client.setModel).toHaveBeenCalledExactlyOnceWith(nextModel.provider, nextModel.id)
    expect(client.setThinkingLevel).toHaveBeenCalledExactlyOnceWith('high')
    expect(sendEvent.mock.calls.map(([channel]) => channel)).toEqual([IPC_EVENTS.AgentEvent, IPC_EVENTS.AgentEvent])
    expect(h.bridge.listSessions).not.toHaveBeenCalled()
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
    expect(live.snapshot(target.cwd, target.sessionPath).events).toHaveLength(80)
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } finally { input.destroy(); output.destroy(); await server.catch(() => {}) }
})
