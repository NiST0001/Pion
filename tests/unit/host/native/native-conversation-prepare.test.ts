import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../../src/main/agent/types'
import { createNativeConversationService, type NativeConversationDependencies } from '../../../../src/host/native/conversation/conversation'
import type { NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import type { SessionInfo } from '../../../../src/shared/types'


function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}
function harness(fresh = false) {
  const cwd = '/fixture/project'
  const sessionPath = '/fixture/agent/sessions/project/session.jsonl'
  const target = { cwd, sessionPath: fresh ? null : sessionPath, sessionId: fresh ? null : 'sdk-session' }
  const start = deferred()
  const pool = new BackendPool()
  const client = { getState: vi.fn(async () => ({ sessionFile: sessionPath, sessionId: 'sdk-session',
    messageCount: 0, pendingMessageCount: 0, isStreaming: false, isCompacting: false })),
    prompt: vi.fn(), getAuth: vi.fn() }
  const backend = { key: 'selected-key', cwd, client, phase: 'starting',
    sessionPath: fresh ? undefined : sessionPath,
    liveState: { revision: 1, snapshot: (cwd: string, sessionPath?: string) =>
      ({ backendId: 'real-backend', cwd, sessionPath, revision: 1, events: [] }) },
    startPromise: start.promise.then(() => { backend.phase = 'running' }) }
  pool.add(backend as unknown as BackendRecord)
  // Real prepare/ensureActiveBackend/syncBackendSession/getSessionInfo methods;
  // only unrelated UI, policy stores and SDK transport are isolated fixtures.
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, activeKey: backend.key, activeCwd: cwd,
    activeSessionPath: fresh ? undefined : sessionPath,
    sessionSelectionGeneration: 1, historyRevision: 1,
    backendKeysBySessionPath: new Map(), yoloSessions: new Set(),
    assertHistoryAvailable: vi.fn(), assertSessionNotQuarantined: vi.fn(),
    getProjectTrust: vi.fn(() => ({ decision: 'trusted' })),
    setActiveBackendStatus: vi.fn(), updateRunSession: vi.fn(), pushRunningSessionPaths: vi.fn(),
    restoreQueuedRuns: vi.fn(), listSessions: vi.fn(async () => []),
    dispatchLifecycle: vi.fn(() => ({ generation: 0 })), projectedQueueSnapshot: vi.fn(() => []),
    readPersistedSessionInfo: vi.fn(() => { throw new Error('unexpected SDK open') })
  })
  return { bridge, backend, client, start, target, sessionPath }
}

function savedSession(h: ReturnType<typeof harness>) {
  const manager = {
    getSessionFile: () => h.sessionPath,
    getHeader: vi.fn((): { id: string | null } | null => ({ id: h.target.sessionId })),
    getCwd: vi.fn(() => h.target.cwd), getBranch: vi.fn(() => []), getLeafId: vi.fn(() => 'current-leaf'), getEntryCount: () => 0
  }
  Object.assign(h.bridge, { desiredModes: new Map(), backendKeysBySessionPath: new Map([[h.sessionPath, h.backend.key]]),
    revokeComputerUseAgent: vi.fn(), pushRunCheckpoint: vi.fn(), pushQueueSnapshot: vi.fn(),
    openCurrentSessionManager: vi.fn(async () => manager), openSessionManager: vi.fn(() => manager) })
  return manager
}

function recoveryHarness(selectionAccepted?: NativeConversationDependencies['selectionAccepted']) {
  const actual = { cwd: '/fixture/project', sessionPath: '/fixture/sessions/draft.jsonl', sessionId: 'sdk-session', selectionRevision: 1 }
  const draft = { ...actual, sessionPath: null, sessionId: null }
  const backendId = 'real-backend'
  let state: SessionInfo = { sessionId: actual.sessionId, sessionFile: actual.sessionPath,
    liveState: { backendId, cwd: actual.cwd, sessionPath: actual.sessionPath, revision: 1, events: [] },
    isStreaming: false, isCompacting: false, messageCount: 0, pendingMessageCount: 0,
    provider: undefined, model: undefined, modelId: undefined }
  const invoke = vi.fn<NativeConversationDependencies['invoke']>(async (method, _params, onAccepted, onInvoked) => {
    if (method === 'project.trust.get') return { decision: 'trusted' }
    if (method === 'session.state') return state
    if (method === 'agent.send') { onInvoked?.(); onAccepted?.() }
  })
  const prepare = vi.fn<NativeConversationDependencies['prepare']>(async (_target, guard) => { guard(); return state })
  const discard = vi.fn(async () => {})
  const prepareNew = vi.fn(async (_target: NativeConversationTarget, _mode: 'build' | 'plan', guard: () => void) => {
    guard(); return { info: state, discard }
  })
  const validateTarget = vi.fn(async () => {})
  const preparedTarget = vi.fn()
  const attachmentsAccepted = vi.fn()
  const consumeReferences = vi.fn()
  const service = createNativeConversationService({ invoke, tracksSendInvocation: true, prepare, prepareNew, validateTarget, assertCurrent: () => {},
    selectionAccepted, preparedTarget, attachmentsAccepted, consumeReferences, resolveAttachments: () => [],
    resolveReferences: (_ids, _logical, _actual, _guard, message) => message })
  const select = (target: NativeConversationTarget = draft) => service.request('conversation.select', JSON.stringify({ target }))
  const media = { attachmentIds: ['attachment-00000000-0000-4000-8000-000000000001'], referenceIds: ['reference-00000000-0000-4000-8000-000000000002'] }
  const send = (target: NativeConversationTarget = draft) => service.request('conversation.send', JSON.stringify({
    target, message: 'draft text', kind: 'send', mode: 'build', ...media }))
  const patchState = (patch: Partial<SessionInfo>) => { state = { ...state, ...patch } }
  const setModel = () => patchState({ provider: 'provider', model: 'Picked Model', modelId: 'picked-model' })
  const methods = () => invoke.mock.calls.map(([method]) => method)
  const start = (target: NativeConversationTarget = draft) => service.request('conversation.start', JSON.stringify({ target, mode: 'plan' }))
  return { draft, actual, backendId, service, select, start, send, invoke, prepare, prepareNew, discard, validateTarget, patchState, setModel, methods,
    state: () => state, media, preparedTarget, attachmentsAccepted, consumeReferences }
}

describe('explicit draft runtime start', () => {
  it('leaves the draft and attachments unbound, exposes model controls, and gives first Send the same backend', async () => {
    const h = recoveryHarness()
    await h.select()
    expect(await h.start()).toEqual({ target: h.draft, phase: 'accepted', info: h.state() })
    expect(h.prepareNew).toHaveBeenCalledWith(h.draft, 'plan', expect.any(Function))
    expect(h.methods()).toEqual(['project.trust.get'])
    expect(h.service.canonicalTarget(h.draft)).toEqual(h.draft)
    expect(h.service.modelTarget(h.draft)).toEqual(h.actual)
    expect(h.service.modelBackendId(h.draft)).toBe(h.backendId)
    expect(await h.start()).toMatchObject({ phase: 'accepted', target: h.draft })
    expect(h.prepareNew).toHaveBeenCalledTimes(1)
    expect(h.prepare).toHaveBeenCalledExactlyOnceWith(h.actual, expect.any(Function), h.backendId)
    expect(h.preparedTarget).not.toHaveBeenCalled()
    const invoked = deferred(), accepted = deferred()
    h.setModel()
    const original = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, params, onAccepted, onInvoked) => {
      if (method !== 'agent.send') return original(method, params, onAccepted, onInvoked)
      onInvoked?.()
      invoked.resolve()
      await accepted.promise
      onAccepted?.()
      throw new Error('metadata sync failed after acceptance')
    })
    const sending = h.send()
    await invoked.promise
    expect(h.service.selectedTarget()).toEqual(h.draft)
    expect(h.preparedTarget).not.toHaveBeenCalled()
    expect(h.attachmentsAccepted).not.toHaveBeenCalled()
    expect(h.prepare).toHaveBeenNthCalledWith(2, h.actual, expect.any(Function), h.backendId)
    expect(h.prepare).toHaveBeenCalledTimes(2)
    expect(h.invoke.mock.calls.filter(([method]) => method === 'agent.send')).toEqual([
      ['agent.send', { message: 'draft text', target: h.actual, expectedBackendId: h.backendId }, expect.any(Function), expect.any(Function)]
    ])
    expect(h.methods()).not.toContain('session.new')
    accepted.resolve()
    expect(await sending).toMatchObject({ phase: 'accepted', target: h.actual })
    expect(h.preparedTarget).toHaveBeenCalledExactlyOnceWith(h.draft, h.actual, expect.any(Function), h.media)
    expect(h.attachmentsAccepted).toHaveBeenCalledExactlyOnceWith(h.media.attachmentIds, h.actual)
    expect(h.consumeReferences).toHaveBeenCalledExactlyOnceWith(h.media.referenceIds)
    h.service.retire()
    await h.service.shutdownExternalMutations()
    expect(h.discard).not.toHaveBeenCalled()
  })

  it('keeps one in-flight allocation and discards it if selection switches before adoption', async () => {
    const h = recoveryHarness()
    const entered = deferred(), ready = deferred()
    h.prepareNew.mockImplementationOnce(async () => {
      entered.resolve(); await ready.promise
      return { info: h.state(), discard: h.discard }
    })
    await h.select()
    const starting = h.start()
    await entered.promise
    expect(await h.start()).toMatchObject({ phase: 'not-sent', errorCode: 'operation-pending' })
    const next = { ...h.draft, selectionRevision: 2 }
    await h.select(next)
    ready.resolve()
    expect(await starting).toEqual({ phase: 'not-sent', target: h.draft, errorCode: 'stale-selection' })
    expect(h.prepareNew).toHaveBeenCalledOnce()
    expect(h.discard).toHaveBeenCalledOnce()
    expect(h.service.selectedTarget()).toEqual(next)
    expect(h.service.modelTarget(next)).toBeUndefined()
  })

  it('separates rejected trust, settled startup failure, and unverified writer exit', async () => {
    const h = recoveryHarness()
    await h.select()
    h.invoke.mockResolvedValueOnce({ decision: 'untrusted' })
    expect(await h.start()).toMatchObject({ phase: 'not-sent', errorCode: 'project-untrusted' })
    expect(h.prepareNew).not.toHaveBeenCalled()
    h.prepareNew.mockRejectedValueOnce(new Error('startup rejected; child closed'))
    expect(await h.start()).toMatchObject({ phase: 'not-sent', errorCode: 'preparation-failed' })
    h.prepareNew.mockRejectedValueOnce(Object.assign(new Error('child exit unverified'), { closeUnknown: true }))
    expect(await h.start()).toMatchObject({ phase: 'unknown', target: h.draft })
    // Subsequent admission belongs to Bridge's actual writer reservation.
    h.prepareNew.mockRejectedValueOnce(new Error('original writer still reserved'))
    expect(await h.start()).toMatchObject({ phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(await h.start()).toMatchObject({ phase: 'accepted', target: h.draft })
    expect(h.prepareNew).toHaveBeenCalledTimes(4)
  })

  it('discards only the unused preparation whose selection was replaced', async () => {
    const h = recoveryHarness()
    await h.select()
    await h.start()
    const next = { ...h.draft, selectionRevision: 2 }
    await h.select(next)
    await h.service.shutdownExternalMutations()
    expect(h.discard).toHaveBeenCalledOnce()
    expect(h.service.modelTarget(next)).toBeUndefined()
    expect(await h.start()).toMatchObject({ phase: 'not-sent', errorCode: 'stale-selection' })
    expect(h.prepareNew).toHaveBeenCalledOnce()
  })

  it('lets a catalog click retire an unused prepared draft through its original cleanup', async () => {
    const h = recoveryHarness()
    await h.select(); await h.start()
    const next = { ...h.actual, sessionPath: '/fixture/sessions/other.jsonl', sessionId: 'other', selectionRevision: 2 }
    expect(await h.service.request('conversation.select', JSON.stringify({ target: next, viewEpoch: 1 })))
      .toMatchObject({ phase: 'accepted', target: next })
    await h.service.shutdownExternalMutations()
    expect(h.discard).toHaveBeenCalledOnce()
    expect(h.service.selectedTarget()).toEqual(next)
    expect(h.methods()).not.toContain('agent.send')
  })

  it('keeps the logical draft unbound on an unknown first Send and never replays it', async () => {
    const h = recoveryHarness()
    await h.select()
    await h.start()
    h.setModel()
    const original = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, params, onAccepted, onInvoked) => {
      if (method !== 'agent.send') return original(method, params, onAccepted, onInvoked)
      onInvoked?.()
      throw new Error('acceptance unknown')
    })
    expect(await h.send()).toMatchObject({ phase: 'unknown', target: h.actual })
    expect(h.service.canonicalTarget(h.draft)).toEqual(h.draft)
    expect(h.preparedTarget).not.toHaveBeenCalled()
    expect(h.attachmentsAccepted).not.toHaveBeenCalled()
    expect(h.methods().filter(method => method === 'agent.send')).toHaveLength(1)
    expect(await h.service.request('conversation.abort', JSON.stringify({ target: h.draft })))
      .toMatchObject({ phase: 'accepted', target: h.actual })
    expect(h.invoke).toHaveBeenCalledWith('agent.abort', { target: h.actual, expectedBackendId: h.backendId })
    h.invoke.mockImplementation(original)
    expect(await h.send()).toMatchObject({ phase: 'accepted', target: h.actual })
    expect(h.prepareNew).toHaveBeenCalledOnce()
    expect(h.methods()).not.toContain('session.new')
    h.service.retire()
    await h.service.shutdownExternalMutations()
    expect(h.discard).not.toHaveBeenCalled()
  })

  it('keeps disposal ownership when first Send rejects before Bridge invokes the SDK', async () => {
    const h = recoveryHarness()
    await h.select(); await h.start(); h.setModel()
    const original = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, params) => {
      if (method === 'agent.send') throw new Error('Bridge admission rejected')
      return original(method, params)
    })
    expect(await h.send()).toMatchObject({ phase: 'not-sent', target: h.draft })
    expect(h.preparedTarget).not.toHaveBeenCalled()
    expect(h.attachmentsAccepted).not.toHaveBeenCalled()
    h.service.retire()
    await h.service.shutdownExternalMutations()
    expect(h.discard).toHaveBeenCalledOnce()
  })

  it('drains the unused preparation on owner retirement', async () => {
    const h = recoveryHarness()
    await h.select()
    await h.start()
    const clean = deferred(), entered = deferred()
    h.discard.mockImplementationOnce(async () => { entered.resolve(); await clean.promise })
    h.service.retire()
    const closed = vi.fn()
    const draining = h.service.shutdownExternalMutations().then(closed)
    await entered.promise
    expect(closed).not.toHaveBeenCalled()
    clean.resolve()
    await draining
    expect(h.discard).toHaveBeenCalledOnce()
  })
})

describe('verified fresh draft model recovery', () => {
  it('keeps logical selection and media until explicit Send reuses the exact runtime', async () => {
    const h = recoveryHarness()
    await h.select()
    expect(h.service.modelTarget(h.draft)).toBeUndefined()
    expect(h.service.modelBackendId(h.draft)).toBeNull()
    expect(h.invoke).not.toHaveBeenCalled()
    expect(await h.send()).toEqual({ target: h.draft, phase: 'not-sent', errorCode: 'model-unavailable' })
    expect(h.service.modelTarget(h.draft)).toEqual(h.actual)
    expect(h.service.modelBackendId(h.draft)).toBe(h.backendId)
    expect(h.service.selectedTarget()).toEqual(h.draft)
    expect(h.service.canonicalTarget(h.draft)).toEqual(h.draft)
    expect(() => h.service.canonicalTarget(h.actual)).toThrow('stale-selection')
    expect(h.preparedTarget).not.toHaveBeenCalled()
    expect(h.attachmentsAccepted).not.toHaveBeenCalled()
    expect(h.consumeReferences).not.toHaveBeenCalled()
    expect(h.methods()).not.toContain('agent.send')
    expect(h.methods().filter(method => method === 'session.new')).toHaveLength(1)
    h.invoke.mockClear()

    expect(await h.select()).toMatchObject({ target: h.draft })
    const wait = deferred()
    const mutation = h.service.withExternalMutation(h.draft, async guard => {
      guard(); await wait.promise; guard(); h.setModel()
    }, h.backendId)
    expect(await h.send()).toMatchObject({ phase: 'not-sent', errorCode: 'operation-pending' })
    wait.resolve(); await mutation
    expect(h.invoke).not.toHaveBeenCalled()
    expect(h.preparedTarget).not.toHaveBeenCalled()
    expect(await h.send()).toMatchObject({ target: h.actual, phase: 'accepted' })
    expect(h.prepare.mock.calls).toEqual([
      [h.draft, expect.any(Function)], [h.actual, expect.any(Function), h.backendId]
    ])
    expect(h.validateTarget).not.toHaveBeenCalled()
    expect(h.methods()).toEqual(['project.trust.get', 'agent.yolo.set', 'project.trust.get', 'session.state', 'agent.send'])
    expect(h.preparedTarget).toHaveBeenCalledExactlyOnceWith(h.draft, h.actual, expect.any(Function), h.media)
    expect(h.attachmentsAccepted).toHaveBeenCalledExactlyOnceWith(h.media.attachmentIds, h.actual)
    expect(h.consumeReferences).toHaveBeenCalledExactlyOnceWith(h.media.referenceIds)
    expect(h.service.canonicalTarget(h.draft)).toEqual(h.actual)
    expect(h.service.modelTarget(h.draft)).toBeUndefined()
    expect(h.service.modelBackendId(h.draft)).toBeNull()
  })

  it.each(['session', 'backend', 'prepared-backend'] as const)('rejects changed %s without a new/switch or dispatch', async mismatch => {
    const h = recoveryHarness(); await h.select(); await h.send()
    h.setModel(); h.invoke.mockClear()
    if (mismatch === 'session') h.patchState({ sessionId: 'replacement' })
    if (mismatch === 'backend') h.patchState({ liveState: { ...h.state().liveState!, backendId: 'replacement' } })
    if (mismatch === 'prepared-backend') h.prepare.mockResolvedValueOnce({ ...h.state(),
      liveState: { ...h.state().liveState!, backendId: 'replacement' } })
    expect(await h.send()).toEqual({ target: h.draft, phase: 'not-sent', errorCode: 'scope-unverified' })
    expect(h.methods()).toEqual(['project.trust.get'])
    expect(h.preparedTarget).not.toHaveBeenCalled()
    expect(h.service.selectedTarget()).toEqual(h.draft)
  })

  it.each(['pending input', 'existing session', 'selection retired'] as const)('publishes no receipt for %s', async scenario => {
    const h = recoveryHarness()
    const target = scenario === 'existing session' ? h.actual : h.draft
    await h.select(target)
    if (scenario === 'pending input') h.patchState({ pendingMessageCount: 1 })
    if (scenario === 'selection retired') {
      const original = h.invoke.getMockImplementation()!
      h.invoke.mockImplementation(async (method, params) => {
        if (method === 'session.state') await h.select({ ...h.draft, selectionRevision: 2 })
        return original(method, params)
      })
    }
    expect(await h.send(target)).toMatchObject({ target, phase: 'not-sent',
      errorCode: scenario === 'selection retired' ? 'stale-selection' : 'model-unavailable' })
    expect(h.service.modelTarget(target)).toBeUndefined()
    expect(h.service.modelBackendId({ ...target, selectionRevision: 2 })).toBeNull()
    expect(h.preparedTarget).not.toHaveBeenCalled()
  })

  it('retires the recovery when the same logical draft is selected with a new revision', async () => {
    const h = recoveryHarness(); await h.select(); await h.send()
    const next = { ...h.draft, selectionRevision: 2 }
    await h.select(next)
    expect(h.service.modelTarget(h.draft)).toBeUndefined()
    expect(h.service.modelBackendId(next)).toBeNull()
    const set = vi.fn(async () => {})
    expect(() => h.service.withExternalMutation(h.actual, set, h.backendId)).toThrow('stale-selection')
    expect(set).not.toHaveBeenCalled()
  })

  it('acknowledges the same draft intent after a first Send bound the backend but did not dispatch', async () => {
    const selectionAccepted = vi.fn()
    const h = recoveryHarness(selectionAccepted)
    const select = () => h.service.request('conversation.select', JSON.stringify({ target: h.draft, viewEpoch: 1 }))
    await select()
    h.setModel()
    const guard = h.service.assertSelected(h.draft)
    const original = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, params) => {
      if (method === 'agent.send') throw new Error('Bridge admission rejected')
      return original(method, params)
    })
    expect(await h.send()).toEqual({ target: h.draft, phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(h.service.selectedTarget()).toEqual(h.actual)
    const calls = h.methods()
    expect(await select()).toEqual({ target: h.draft, phase: 'accepted' })
    expect(selectionAccepted.mock.calls).toEqual([[h.draft, true, 1], [h.draft, false, 1]])
    expect(guard).not.toThrow()
    expect(h.service.canonicalTarget(h.draft)).toEqual(h.actual)
    expect(h.service.selectedTarget()).toEqual(h.actual)
    expect(h.methods()).toEqual(calls)
    expect(h.preparedTarget).toHaveBeenCalledExactlyOnceWith(h.draft, h.actual, expect.any(Function), h.media)
    expect(h.attachmentsAccepted).not.toHaveBeenCalled()
    expect(h.consumeReferences).not.toHaveBeenCalled()
  })

  it('retains an invoked dispatch without replay and allows a later explicit mutation', async () => {
    const h = recoveryHarness(); await h.select(); await h.send()
    const set = vi.fn(async () => {})
    await expect(h.service.withExternalMutation(h.draft, set, 'replacement')).rejects.toThrow('scope-unverified')
    expect(set).not.toHaveBeenCalled()
    h.setModel()
    const original = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, params, onAccepted, onInvoked) => {
      if (method !== 'agent.send') return original(method, params, onAccepted, onInvoked)
      onInvoked?.()
      throw new Error('transport lost after dispatch')
    })
    expect(await h.send()).toMatchObject({ target: h.actual, phase: 'unknown', errorCode: 'dispatch-unknown' })
    expect(h.service.modelTarget(h.draft)).toBeUndefined()
    expect(h.service.selectedTarget()).toEqual(h.actual)
    await h.service.withExternalMutation(h.actual, set, h.backendId)
    expect(set).toHaveBeenCalledOnce()
    expect(h.methods().filter(method => method === 'agent.send')).toHaveLength(1)
    expect(h.attachmentsAccepted).not.toHaveBeenCalled()
    expect(h.consumeReferences).not.toHaveBeenCalled()
  })
})

describe('explicit native Send Bridge preparation', () => {
  it('metadata returns without awaiting startup or opening the persisted session', async () => {
    const h = harness()
    expect(await h.bridge.getNativeConversationState()).toBeNull()
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(h.client.getAuth).not.toHaveBeenCalled()
    h.start.resolve()
  })

  it('propagates running getState rejection without persisted SDK open or startup', async () => {
    const h = harness(); h.start.resolve(); await h.backend.startPromise
    const error = new Error('existing RPC unknown')
    h.client.getState.mockRejectedValueOnce(error)
    const start = h.bridge.ensureActiveBackend = vi.fn()
    await expect(h.bridge.getNativeConversationState()).rejects.toBe(error)
    expect(h.client.getState).toHaveBeenCalledTimes(1)
    expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
    expect(start).not.toHaveBeenCalled()
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(h.client.getAuth).not.toHaveBeenCalled()
  })

  it('keeps an existing state RPC pending beyond the metadata fallback deadline', async () => {
    vi.useFakeTimers()
    try {
      const h = harness(); h.start.resolve(); await h.backend.startPromise
      const wait = deferred()
      const state = await h.client.getState()
      h.client.getState.mockImplementationOnce(async () => { await wait.promise; return state })
      let settled = false
      const pending = h.bridge.getNativeConversationState().finally(() => { settled = true })
      await vi.advanceTimersByTimeAsync(2_001)
      expect(settled).toBe(false)
      expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
      wait.resolve()
      expect(await pending).toMatchObject({ sessionId: 'sdk-session' })
    } finally { vi.useRealTimers() }
  })

  it.each(['selection', 'backend', 'client', 'owner'] as const)(
    'rejects late running state after %s retirement without opening history', async mutation => {
      const h = harness(); h.start.resolve(); await h.backend.startPromise
      const wait = deferred()
      const state = await h.client.getState()
      h.client.getState.mockImplementationOnce(async () => { await wait.promise; return state })
      const pending = h.bridge.getNativeConversationState()
      if (mutation === 'selection') h.bridge.sessionSelectionGeneration += 2
      if (mutation === 'backend') h.bridge.activeKey = 'other-backend'
      if (mutation === 'client') h.backend.client = { ...h.client }
      if (mutation === 'owner') h.bridge.win = { isDestroyed: () => false }
      wait.resolve()
      expect(await pending).toBeNull()
      expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
      expect(h.client.prompt).not.toHaveBeenCalled()
      expect(h.client.getAuth).not.toHaveBeenCalled()
    })

  it.each([false, true])('awaits the existing backend and synchronizes authoritative STATE (fresh=%s)', async fresh => {
    const h = harness(fresh)
    const assertCurrent = vi.fn()
    const pending = h.bridge.prepareNativeConversation(h.target, assertCurrent)
    expect(h.client.getState).not.toHaveBeenCalled()
    h.start.resolve()
    expect(await pending).toMatchObject({ sessionId: 'sdk-session', sessionFile: h.sessionPath,
      liveState: { backendId: 'real-backend', cwd: h.target.cwd, sessionPath: h.sessionPath } })
    expect(h.bridge.activeSessionPath).toBe(h.sessionPath)
    expect(h.client.getState).toHaveBeenCalledTimes(2)
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(h.client.getAuth).not.toHaveBeenCalled()
    expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
    expect(assertCurrent).toHaveBeenCalled()
  })

  it('checks trust before awaiting startup or querying SDK state', async () => {
    const h = harness()
    h.bridge.getProjectTrust.mockReturnValue({ decision: 'ask' })
    await expect(h.bridge.prepareNativeConversation(h.target, () => {})).rejects.toThrow('untrusted')
    expect(h.client.getState).not.toHaveBeenCalled()
    h.start.resolve()
  })

  it.each(['selection', 'history', 'client', 'owner'])('rejects late startup after %s changes', async mutation => {
    const h = harness()
    let live = true
    const pending = h.bridge.prepareNativeConversation(h.target, () => { if (!live) throw new Error('retired') })
    if (mutation === 'selection') h.bridge.sessionSelectionGeneration += 2
    if (mutation === 'history') h.bridge.historyRevision += 1
    if (mutation === 'client') h.backend.client = { ...h.client }
    if (mutation === 'owner') live = false
    h.start.resolve()
    await expect(pending).rejects.toThrow()
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.prompt).not.toHaveBeenCalled()
  })

  it.each(['plan', 'build', 'unknown'])('observes cold mode from the owned runtime branch (%s)', async expected => {
    const h = harness()
    h.bridge.host = { nativeScopedEvents: true }
    h.bridge.sessionInfoSnapshots = new WeakMap()
    Object.assign(h.backend.liveState, { backendId: 'real-backend' })
    const planPath = '/fixture/profile/runtime/pion-plan-mode-extension.ts'
    const epoch = {}
    Object.assign(h.backend, { capabilityNoticeEpoch: epoch, capability: { epoch, noticeClient: h.client,
      planCommandPath: planPath, commands: [{ name: 'plan', source: 'extension',
        sourceInfo: { path: planPath, source: 'cli', scope: 'temporary', origin: 'top-level' } }] } })
    const getEntries = vi.fn(async () => {
      if (expected === 'unknown') throw new Error('observation unavailable')
      return { leafId: 'chosen', entries: [
        { id: 'chosen', parentId: null, type: 'custom', customType: 'plan-mode-state', data: { enabled: expected === 'plan' } },
        { id: 'abandoned', parentId: null, type: 'custom', customType: 'plan-mode-state', data: { enabled: expected !== 'plan' } }
      ] }
    })
    Object.assign(h.client, { getEntries })
    savedSession(h)
    const pending = h.bridge.prepareNativeConversation(h.target, () => {}, { resume: true })
    h.start.resolve()
    const info = await pending
    expect(info).toMatchObject({ sessionId: 'sdk-session', sessionFile: h.sessionPath,
      nativeControls: { active: true, mode: expected === 'unknown' ? null : expected } })
    expect(h.bridge.sessionInfoSnapshots.get(h.backend).info.nativeControls).toEqual(info.nativeControls)
    expect(h.bridge.openCurrentSessionManager).toHaveBeenCalledOnce()
    expect(h.bridge.openSessionManager).not.toHaveBeenCalled()
    expect(h.client.getState).toHaveBeenCalledOnce()
    expect(getEntries).toHaveBeenCalledOnce()
    expect(h.bridge.listSessions).not.toHaveBeenCalled()
    // The next actual session lifecycle can still discover/publish rows.
    await h.bridge.syncBackendSession(h.backend)
    expect(h.bridge.listSessions).toHaveBeenCalledExactlyOnceWith(h.target.cwd)
    expect((h.backend as unknown as BackendRecord).modePrimed).toBe(expected === 'unknown' ? undefined : expected)
    if (expected === 'unknown') {
      // A cached State/mode read has no branch observation to repair this null.
      expect((await h.bridge.getNativeConversationState()).nativeControls.mode).toBeNull()
      expect(getEntries).toHaveBeenCalledOnce()
      getEntries.mockResolvedValue({ leafId: 'retry', entries: [
        { id: 'retry', parentId: null, type: 'custom', customType: 'plan-mode-state', data: { enabled: false } }
      ] })
      const recovered = await h.bridge.prepareNativeConversation(h.target, () => {}, { resume: true })
      expect(recovered.nativeControls.mode).toBe('build')
      expect(getEntries).toHaveBeenCalledTimes(2)
      expect(h.bridge.backendPool.get(h.backend.key)).toBe(h.backend)
      expect(h.backend.client).toBe(h.client)
    }
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
  })

  it('propagates a settled state RPC failure and later reuses the same busy backend on explicit resume', async () => {
    const h = harness(); const manager = savedSession(h)
    h.start.resolve(); await h.backend.startPromise
    const error = new Error('state read failed')
    h.client.getState.mockRejectedValueOnce(error)
    await expect(h.bridge.prepareNativeConversation(h.target, () => {}, { resume: true })).rejects.toBe(error)
    const state = { ...await h.client.getState(), isStreaming: true, pendingMessageCount: 2 }
    h.client.getState.mockResolvedValue(state)
    await expect(h.bridge.prepareNativeConversation(h.target, () => {}, { resume: true })).resolves.toMatchObject({
      sessionId: h.target.sessionId, pendingMessageCount: 2, isStreaming: true, liveState: { backendId: 'real-backend' }
    })
    expect(manager.getBranch).toHaveBeenCalledOnce()
    expect(h.client.prompt).not.toHaveBeenCalled()
  })

  it.each(['missing header', 'header id', 'cwd'] as const)('rejects a different SDK session (%s) before activation', async mismatch => {
    const h = harness()
    const manager = savedSession(h)
    if (mismatch === 'missing header') manager.getHeader.mockReturnValue(null)
    if (mismatch === 'header id') manager.getHeader.mockReturnValue({ id: 'other-session' })
    if (mismatch === 'cwd') manager.getCwd.mockReturnValue(`${h.target.cwd}-other`)
    await expect(h.bridge.prepareNativeConversation(h.target, () => {}, { resume: true })).rejects.toThrow('history identity changed')
    expect(manager.getBranch).not.toHaveBeenCalled()
    expect(h.client.getState).not.toHaveBeenCalled()
  })

  it.each(['owner', 'selection', 'trust'] as const)(
    'rechecks %s after SDK open and before reading identity', async retired => {
      const h = harness()
      const ready = deferred()
      const manager = savedSession(h)
      h.bridge.openCurrentSessionManager = vi.fn(async () => { await ready.promise; return manager })
      let current = true
      const pending = h.bridge.prepareNativeConversation(h.target, () => { if (!current) throw new Error('retired') }, { resume: true })
      if (retired === 'owner') current = false
      if (retired === 'selection') h.bridge.sessionSelectionGeneration++
      if (retired === 'trust') h.bridge.getProjectTrust.mockReturnValue({ decision: 'ask' })
      ready.resolve()
      await expect(pending).rejects.toThrow()
      expect(manager.getHeader).not.toHaveBeenCalled()
      expect(h.client.getState).not.toHaveBeenCalled()
    })

  it('rejects mismatching real session id without issuing a prompt', async () => {
    const h = harness(); h.start.resolve()
    await expect(h.bridge.prepareNativeConversation({ ...h.target, sessionId: 'wrong-id' }, () => {}))
      .rejects.toThrow('identity')
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
  })
})
