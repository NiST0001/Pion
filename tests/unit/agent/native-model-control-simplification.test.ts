import { EventEmitter } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../src/main/agent/backend-pool'
import { newBackendCapabilityState } from '../../../src/main/agent/capability-state'
import { LiveSessionProjection } from '../../../src/main/agent/live-session-state'
import type { BackendRecord } from '../../../src/main/agent/types'
import { CAPABILITY_RUNTIME_COMMAND, CAPABILITY_RUNTIME_SOURCE } from '../../../src/shared/capability-settings'
import type { RunOperation } from '../../../src/shared/operations'
import { DEFAULT_SUBAGENTS_ENABLED } from '../../../src/shared/subagents'

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(accept => { resolve = accept })
  return { promise, resolve }
}

function fixture(verified = true, key = 'A', root = '/fixture') {
  const target = { cwd: join(root, 'project'), sessionPath: join(root, `${key}.jsonl`), sessionId: key, selectionRevision: 1 }
  const model = { provider: 'fixture', id: 'model', api: 'sdk-api', name: 'Fixture model', reasoning: true,
    thinkingLevelMap: { minimal: null, xhigh: 'xhigh' } }
  const selection = { provider: model.provider, id: model.id, transport: model.api }
  const state = { sessionFile: target.sessionPath, sessionId: target.sessionId, model, thinkingLevel: 'low',
    isStreaming: true, isCompacting: true, pendingMessageCount: 2, messageCount: 0 }
  const client = {
    getState: vi.fn(async () => ({ ...state })), getAvailableModels: vi.fn(async () => [model, { ...model, api: 'other-api' }]),
    getAvailableThinkingLevels: vi.fn(async () => ['off']),
    setModel: vi.fn(async (_provider: string, _id: string) => model),
    setThinkingLevel: vi.fn(async (_level: string) => { state.thinkingLevel = 'xhigh' })
  }
  const capability = newBackendCapabilityState(1)
  const liveState = new LiveSessionProjection()
  const backend = { key, cwd: target.cwd, sessionPath: target.sessionPath, client, capability, liveState, phase: 'running',
    busy: true, compacting: true, pendingRunIds: ['queued'], localFollowUps: [{ runId: 'queued', text: 'queued', images: [] }],
    controlDispatchPromises: new Set<Promise<unknown>>(), startPromise: Promise.resolve() }
  const record = backend as unknown as BackendRecord
  const backendPool = new BackendPool()
  backendPool.add(record)
  const win = { isDestroyed: () => false, webContents: { mainFrame: {}, send: vi.fn() } }
  const receipt = { cwd: target.cwd, client, capability, capabilityEpoch: capability.epoch,
    sessionPath: target.sessionPath, info: { sessionId: target.sessionId, sessionFile: target.sessionPath } }
  const bridge = Object.assign(Object.create(AgentBridge.prototype) as object, {
    backendPool, win, host: { nativeScopedEvents: true }, activeKey: key, activeCwd: target.cwd,
    activeSessionPath: target.sessionPath, sessionSelectionGeneration: 1,
    sessionInfoSnapshots: new WeakMap(verified ? [[backend, receipt]] : []),
    getProjectTrust: vi.fn(() => ({ decision: 'trusted' })),
    ensureActiveBackend: vi.fn(), capabilityHasPendingInteraction: vi.fn(() => true),
    desiredModes: new Map(),
    sessionModelPreferences: { setSessionModel: vi.fn(async () => {}) }
  })
  const api = bridge as unknown as AgentBridge
  const idle = () => {
    Object.assign(state, { isStreaming: false, isCompacting: false, pendingMessageCount: 0 })
    Object.assign(record, { busy: false, compacting: false, modePrimed: 'build' })
    backend.localFollowUps.length = backend.pendingRunIds.length = 0
    Object.assign(capability, { state: 'applied', appliedRevision: capability.requestedRevision })
  }
  return { api, idle, record, backend, capability, bridge, client, state, target, selection, pool: backendPool, publish: win.webContents.send,
    lease: (assertCurrent = () => {}) => api.captureNativeModelControl(target, assertCurrent)! }
}

it('reads one owned state and one catalogue, getting levels from the sampled SDK model', async () => {
  const h = fixture()
  h.client.getAvailableModels.mockImplementationOnce(async () => {
    // The intervening SDK change does not invalidate the previous state sample.
    h.state.thinkingLevel = 'xhigh'
    return [h.state.model]
  })
  await expect(h.lease().read()).resolves.toEqual({
    models: [{ ...h.selection, reasoning: true, name: 'Fixture model' }], selected: h.selection,
    thinking: 'low', thinkingLevels: ['off', 'low', 'medium', 'high', 'xhigh']
  })
  expect(h.client.getState).toHaveBeenCalledTimes(1)
  expect(h.client.getAvailableModels).toHaveBeenCalledTimes(1)
  expect(h.client.getAvailableThinkingLevels).not.toHaveBeenCalled()
  expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
})

it('uses provider/id for one SDK setter each, preserves the dirty hint and reports actual clamped thinking on read', async () => {
  const h = fixture(), lease = h.lease()
  await lease.setModel({ ...h.selection, transport: 'other-api' })
  await lease.setThinking('max')
  expect(h.client.getState).not.toHaveBeenCalled()
  expect(h.client.getAvailableModels).not.toHaveBeenCalled()
  expect(h.client.setModel).toHaveBeenCalledExactlyOnceWith(h.selection.provider, h.selection.id)
  expect(h.client.setThinkingLevel).toHaveBeenCalledExactlyOnceWith('max')
  expect(h.bridge.capabilityHasPendingInteraction).not.toHaveBeenCalled()
  expect(h.bridge.sessionModelPreferences.setSessionModel).toHaveBeenCalledExactlyOnceWith(
    h.target.sessionPath, { provider: h.selection.provider, modelId: h.selection.id }, expect.any(Function))
  expect(h.publish).toHaveBeenCalledExactlyOnceWith(expect.any(String), expect.objectContaining({
    entry: { type: 'model_change' }, _pionLive: h.backend.liveState.metadata(h.target.cwd, h.target.sessionPath)
  }))
  await expect(lease.read()).resolves.toMatchObject({ selected: h.selection, thinking: 'xhigh' })
  expect(h.capability).not.toHaveProperty('quarantined')
})

it('reads and changes only selected A while Bridge has B active and other business is busy', async () => {
  const a = fixture(), b = fixture(true, 'B')
  a.pool.add(b.record)
  const otherWork = new Promise<void>(() => {})
  Object.assign(a.bridge, {
    activeKey: b.backend.key, activeSessionPath: b.target.sessionPath,
    providerReloading: true, providerMutationInFlight: true, newSessionInFlight: otherWork, messageRevertInFlight: true
  })
  b.capability.applyPromise = otherWork
  const lease = a.lease()
  await expect(lease.read()).resolves.toMatchObject({ selected: a.selection })
  const write = lease.setModel(a.selection)
  a.bridge.sessionSelectionGeneration++ // Bridge generation does not own native selection.
  await write
  await lease.setThinking('max')
  expect(a.client.setModel).toHaveBeenCalledExactlyOnceWith(a.selection.provider, a.selection.id)
  expect(a.client.setThinkingLevel).toHaveBeenCalledExactlyOnceWith('max')
  for (const operation of Object.values(b.client)) expect(operation).not.toHaveBeenCalled()
  expect(a.bridge.ensureActiveBackend).not.toHaveBeenCalled()
  expect(a.bridge.activeKey).toBe(b.backend.key)
  expect(a.bridge.sessionModelPreferences.setSessionModel).toHaveBeenCalledExactlyOnceWith(
    a.target.sessionPath, { provider: a.selection.provider, modelId: a.selection.id }, expect.any(Function))
  expect(a.publish).toHaveBeenCalledExactlyOnceWith(expect.any(String), expect.objectContaining({
    _pionLive: a.backend.liveState.metadata(a.target.cwd, a.target.sessionPath)
  }))
  expect(b.capability.applyPromise).toBe(otherWork)
  expect(a.capability).not.toHaveProperty('quarantined')
  // Actual runtime retirement remains separate from unrelated work.
  a.backend.phase = 'error'
  await expect((a.bridge as unknown as AgentBridge).getNativeConversationState(a.target)).rejects.toThrow('backend is retired')
})

it('lets the caller retire a reserved write on a real A to B selection change', async () => {
  const h = fixture()
  let selected = h.target.sessionId
  const lease = h.lease(() => {
    if (selected !== h.target.sessionId) throw new Error('Native UI selection retired')
  })
  const write = lease.setModel(h.selection)
  selected = 'B'
  await expect(write).rejects.toThrow('Native UI selection retired')
  expect(h.client.setModel).not.toHaveBeenCalled()
  expect(h.publish).not.toHaveBeenCalled()
})

it.each<{ reason: string; retire(h: ReturnType<typeof fixture>): void }>([
  { reason: 'history mutation', retire: h => { Object.assign(h.backend, { historyMutation: true }) } },
  { reason: 'failed history stop', retire: h => { Object.assign(h.backend, { historyStopFailed: true }) } },
  { reason: 'actual client stop', retire: h => { Object.assign(h.backend, { historyStop: { client: h.client, promise: new Promise<void>(() => {}) } }) } },
  { reason: 'host closing', retire: h => { Object.assign(h.bridge, { hostServicesClosing: true }) } },
  { reason: 'backend no longer running', retire: h => { h.backend.phase = 'error' } }
])('rejects lookup and reserved dispatch after $reason', async ({ retire }) => {
  const h = fixture()
  const write = h.lease().setThinking('max')
  retire(h)
  expect(() => h.lease()).toThrow('backend is retired')
  await expect(write).rejects.toThrow('target retired')
  expect(h.client.setThinkingLevel).not.toHaveBeenCalled()
})

it('dispatches one setter without identity preflight and verifies actual state on read when the owned receipt is missing', async () => {
  const h = fixture(false), lease = h.lease()
  await lease.setModel(h.selection)
  expect(h.client.getState).not.toHaveBeenCalled()
  expect(h.client.getAvailableModels).not.toHaveBeenCalled()
  expect(h.client.setModel).toHaveBeenCalledExactlyOnceWith(h.selection.provider, h.selection.id)
  h.client.getState.mockResolvedValueOnce({ ...h.state, sessionId: 'retired' })
  await expect(lease.read()).rejects.toThrow('identity unverified')
  expect(h.client.getAvailableModels).not.toHaveBeenCalled()
  await expect(lease.read()).resolves.toMatchObject({ selected: h.selection })
  expect(h.client.getState).toHaveBeenCalledTimes(2)
  expect(h.client.getAvailableModels).toHaveBeenCalledTimes(1)
  expect(h.client.setModel).toHaveBeenCalledTimes(1)
})

it('returns an ordinary SDK failure unchanged, releases its control, and allows an explicit retry', async () => {
  const h = fixture(), lease = h.lease()
  const failure = new Error('SDK rejected this model')
  h.client.setModel.mockRejectedValueOnce(failure)
  await expect(lease.setModel(h.selection)).rejects.toBe(failure)
  expect(h.record.modelControlPromises?.size).toBe(0)
  expect(h.backend.controlDispatchPromises.size).toBe(0)
  expect(h.capability).not.toHaveProperty('quarantined')
  expect(h.client.setModel).toHaveBeenCalledTimes(1)
  expect(h.publish).not.toHaveBeenCalled()
  expect(h.bridge.sessionModelPreferences.setSessionModel).not.toHaveBeenCalled()
  await expect(lease.setModel(h.selection)).resolves.toBeUndefined()
  expect(h.client.setModel).toHaveBeenCalledTimes(2)
})

it('holds the actual SDK Promise after client retirement and rejects late publication', async () => {
  const h = fixture()
  const rpc = deferred<typeof h.state.model>()
  h.client.setModel.mockReturnValueOnce(rpc.promise)
  const lease = h.lease()
  const pending = lease.setModel(h.selection)
  await Promise.resolve()
  expect(h.client.setModel).toHaveBeenCalledTimes(1)
  expect(h.record.modelControlPromises?.has(pending)).toBe(true)
  const replacement = fixture().client
  h.backend.client = replacement
  expect(h.record.modelControlPromises?.size).toBe(1)
  rpc.resolve(h.state.model)
  await expect(pending).rejects.toThrow('retired')
  expect(() => lease.setThinking('max')).toThrow('retired')
  expect(replacement.setModel).not.toHaveBeenCalled()
  expect(replacement.setThinkingLevel).not.toHaveBeenCalled()
  expect(h.record.modelControlPromises?.size).toBe(0)
  expect(h.publish).not.toHaveBeenCalled()
  expect(h.bridge.sessionModelPreferences.setSessionModel).not.toHaveBeenCalled()
})

it('sends first Enter directly on the prepared backend while the SDK model writer is held', async () => {
  const h = fixture()
  h.idle()
  const rpc = deferred<typeof h.state.model>()
  h.client.setModel.mockReturnValueOnce(rpc.promise)
  const prompt = vi.fn(async () => 'started')
  Object.assign(h.client, { prompt })
  const create = vi.fn((run: RunOperation) => run)
  Object.assign(h.bridge, {
    runStore: { create, update: vi.fn() }, pushRunCheckpoint: vi.fn(), pushRunningSessionPaths: vi.fn(),
    syncBackendSession: vi.fn(), pushSessionInfo: vi.fn(), refreshSidebarSessions: vi.fn()
  })
  const pending = h.lease().setModel(h.selection)
  await Promise.resolve()
  expect(h.client.setModel).toHaveBeenCalledTimes(1)
  expect(h.record.queueAutoReady).toBeUndefined()
  const accepted = vi.fn(), invoked = vi.fn()
  await h.api.send('first Enter', [], vi.fn(), accepted, invoked)
  expect(prompt).toHaveBeenCalledExactlyOnceWith('first Enter', [])
  expect(create).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ kind: 'prompt', state: 'dispatching' }))
  expect(invoked).toHaveBeenCalledTimes(1)
  expect(accepted).toHaveBeenCalledTimes(1)
  expect(h.backend.localFollowUps).toEqual([])
  expect(h.record.modelControlPromises?.has(pending)).toBe(true)
  expect(h.backend.controlDispatchPromises.size).toBe(0)
  rpc.resolve(h.state.model)
  await pending
  expect(prompt).toHaveBeenCalledTimes(1)
  expect(h.record.queueAutoReady).toBe(false)
  expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
})

it('waits for the model writer before replacing the runtime and fences leases during same-client replacement', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-model-runtime-'))
  try {
    const h = fixture(true, 'A', root)
    h.idle()
    h.bridge.capabilityHasPendingInteraction.mockReturnValue(false)
    const { requestedRevision: revision } = h.capability
    const settings = { revision }
    h.capability.planCommandPath = '<inline:fixture-plan>'
    const command = (name: string, path: string, description = '') => ({ name, description, source: 'extension',
      sourceInfo: { path, source: 'inline', scope: 'temporary', origin: 'top-level' } })
    const getCommands = vi.fn(async () => [
      command(CAPABILITY_RUNTIME_COMMAND, CAPABILITY_RUNTIME_SOURCE, JSON.stringify({ version: 1, revision,
        runtimeId: 'replacement', cwd: h.target.cwd, sessionPath: h.target.sessionPath,
        subagentsEnabled: DEFAULT_SUBAGENTS_ENABLED, items: [], notices: [] })),
      command('plan', h.capability.planCommandPath!)
    ])
    Object.assign(h.bridge, { capabilitySettings: { get: async () => settings, getSnapshot: () => settings }, pushSessionInfo: vi.fn() })
    const entered = deferred<void>(), replacement = deferred<{ cancelled: boolean }>()
    const newSession = vi.fn(() => { entered.resolve(); return replacement.promise })
    Object.assign(h.client, { newSession, getCommands, prompt: vi.fn(async () => 'handled') })
    const rpc = deferred<typeof h.state.model>()
    h.client.setModel.mockReturnValueOnce(rpc.promise)
    const lease = h.lease(), pending = lease.setModel(h.selection)
    await Promise.resolve()
    expect(h.client.setModel).toHaveBeenCalledTimes(1)
    h.api.notifyPluginResourcesChanged()
    await Promise.resolve()
    expect(h.capability.resourceGeneration).toBe(1)
    expect(h.capability.applyPromise).toBeUndefined()
    expect(newSession).not.toHaveBeenCalled()

    rpc.resolve(h.state.model)
    await pending
    await entered.promise
    const applying = h.capability.applyPromise
    expect(applying).toBeDefined()
    expect(h.backend.client).toBe(h.client)
    expect(h.backend.sessionPath).toBe(h.target.sessionPath)
    expect(() => h.lease()).toThrow('backend is retired')
    await expect(lease.read()).rejects.toThrow('target retired')
    expect(() => lease.setThinking('max')).toThrow('target retired')
    expect(h.client.setThinkingLevel).not.toHaveBeenCalled()

    replacement.resolve({ cancelled: false })
    await applying
    await Promise.resolve() // Allow the scheduler to retire the application receipt.
    expect(h.capability.applyPromise).toBeUndefined()
    expect(h.capability).toMatchObject({ state: 'applied', appliedResourceGeneration: 1, notice: { runtimeId: 'replacement' } })
    expect(h.capability).not.toHaveProperty('quarantined')
    expect(() => lease.assertCurrent()).toThrow('target retired')
    await expect(h.lease().read()).resolves.toMatchObject({ selected: h.selection })
  } finally { await rm(root, { recursive: true, force: true }) }
})

it('keeps normal shutdown pending after process close until the captured model writer settles', async () => {
  const h = fixture()
  h.idle()
  const child = Object.assign(new EventEmitter(), { exitCode: 0, signalCode: null,
    stdio: Array.from({ length: 3 }, () => ({ closed: true })) })
  const stop = vi.fn(async () => {})
  Object.assign(h.client, { process: child, stop })
  Object.assign(h.bridge, {
    backendKeysBySessionPath: new Map([[h.target.sessionPath, h.backend.key]]),
    pendingRequests: { getToolPermissionRequests: () => [], clearAll: vi.fn() }, providerAuthUi: { cancel: vi.fn() },
    clearBackendToolPermissionRequests: vi.fn(), clearBackendExtensionUiRequests: vi.fn(),
    interruptBackendRuns: vi.fn(), pushRunningSessionPaths: vi.fn(), pushRunCheckpoint: vi.fn(), setStatus: vi.fn(),
    runStore: { flush: vi.fn() }
  })
  const rpc = deferred<typeof h.state.model>()
  h.client.setModel.mockReturnValueOnce(rpc.promise)
  const pending = h.lease().setModel(h.selection)
  await Promise.resolve()
  expect(h.client.setModel).toHaveBeenCalledTimes(1)
  const finished = vi.fn()
  const closing = h.api.stop().then(finished)
  await new Promise<void>(resolve => setImmediate(resolve))
  expect(stop).toHaveBeenCalledTimes(1)
  expect(finished).not.toHaveBeenCalled()
  expect(h.pool.get(h.backend.key)).toBe(h.record)
  expect(() => h.lease()).toThrow('backend is retired')
  rpc.resolve(h.state.model)
  await expect(pending).rejects.toThrow('target retired')
  await closing
  expect(finished).toHaveBeenCalledTimes(1)
  expect(h.pool.get(h.backend.key)).toBeUndefined()
  expect(h.record.modelControlPromises?.size).toBe(0)
  expect(h.capability).not.toHaveProperty('quarantined')
  expect(h.publish).not.toHaveBeenCalled()
})
