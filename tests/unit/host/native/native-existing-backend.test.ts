import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../../src/main/agent/types'


function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((accept, fail) => { resolve = accept; reject = fail })
  return { promise, resolve, reject }
}

function harness() {
  const pool = new BackendPool()
  const create = (name: string) => {
    const target = { cwd: '/fixture/project', sessionPath: `/fixture/${name}.jsonl`, sessionId: `session-${name}` }
    const state = { sessionFile: target.sessionPath, sessionId: target.sessionId,
      isStreaming: false, isCompacting: false, messageCount: 1, pendingMessageCount: 0 }
    const client = { getState: vi.fn(async () => state), abort: vi.fn(async () => {}),
      prompt: vi.fn(async () => undefined), steer: vi.fn(async () => undefined) }
    const backend = { key: name, cwd: target.cwd, sessionPath: target.sessionPath, client,
      phase: 'running', busy: false, compacting: false, queueRevision: 7, pendingRunIds: [] as string[],
      localFollowUps: [] as { runId: string; text: string; images: [] }[], modePrimed: 'build',
      liveState: { backendId: `backend-${name}`, revision: 1, snapshot: () => ({
        backendId: `backend-${name}`, cwd: target.cwd, sessionPath: target.sessionPath, revision: 1, events: [] }) } }
    pool.add(backend as unknown as BackendRecord)
    return { target, state, client, backend }
  }
  const a = create('A'), b = create('B')
  const runs = new Map<string, any>()
  const win = { webContents: { id: 1, isDestroyed: () => false }, isDestroyed: () => false }
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, activeKey: b.backend.key, activeCwd: b.target.cwd, activeSessionPath: b.target.sessionPath,
    historyRevision: 1, sessionSelectionGeneration: 3, win, yoloSessions: new Set(), desiredModes: new Map(),
    sessionInfoSnapshots: new WeakMap(),
    runStore: { get: (id: string) => runs.get(id), update: (id: string, update: (run: any) => void) => update(runs.get(id)) },
    projectedQueueSnapshot: vi.fn(() => []), pushQueueSnapshot: vi.fn(),
    pushRunningSessionPaths: vi.fn(), scheduleCapabilityApplications: vi.fn(),
    dispatchNextLocalFollowUp: vi.fn(), resetRunCheckpoint: vi.fn(),
    syncBackendSession: vi.fn(async () => {}),
    ensureActiveBackend: vi.fn(() => { throw new Error('unexpected startup') }),
    readPersistedSessionInfo: vi.fn(() => { throw new Error('unexpected SDK open') })
  })
  const queue = (id = 'run-A') => {
    const run = { id, cwd: a.target.cwd, sessionPath: a.target.sessionPath, state: 'queued', tools: [],
      prompt: { message: 'original', images: [] } }
    runs.set(id, run)
    a.backend.localFollowUps.push({ runId: id, text: 'original', images: [] })
    a.backend.pendingRunIds.push(id)
    return { request: { runId: id, cwd: a.target.cwd, sessionFile: a.target.sessionPath,
      backendId: 'backend-A', queueRevision: 7 }, run }
  }
  return { bridge, pool, a, b, queue, runs }
}

describe('native exact existing backend controls with another active backend', () => {
  it('queries A through its original client without selecting, starting or opening history', async () => {
    const h = harness()
    expect(await h.bridge.getNativeConversationState(h.a.target)).toMatchObject({
      sessionId: h.a.target.sessionId, liveState: { backendId: 'backend-A' } })
    expect(h.a.client.getState).toHaveBeenCalledTimes(1)
    expect(h.b.client.getState).not.toHaveBeenCalled()
    expect(h.bridge.activeKey).toBe('B')
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
    expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
  })

  it('returns null for a fresh/null target and rejects incomplete or mismatching identity', async () => {
    const h = harness()
    expect(await h.bridge.getNativeConversationState(null)).toBeNull()
    expect(await h.bridge.getNativeConversationState({ ...h.a.target, sessionPath: null, sessionId: null })).toBeNull()
    await expect(h.bridge.getNativeConversationState({ ...h.a.target, sessionId: null })).rejects.toThrow('incomplete')
    await expect(h.bridge.getNativeConversationState({ ...h.a.target, sessionId: 'other' })).rejects.toThrow('unverified')
    expect(h.b.client.getState).not.toHaveBeenCalled()
  })

  it.each(['client', 'owner', 'pool', 'path', 'quarantine'] as const)('rejects late state after %s retirement', async change => {
    const h = harness(), wait = deferred<typeof h.a.state>()
    h.a.client.getState.mockReturnValueOnce(wait.promise)
    const pending = h.bridge.getNativeConversationState(h.a.target)
    if (change === 'client') h.a.backend.client = { ...h.a.client }
    if (change === 'owner') h.bridge.win = { ...h.bridge.win }
    if (change === 'pool') h.bridge.backendPool = new BackendPool()
    if (change === 'path') h.a.backend.sessionPath = '/fixture/changed.jsonl'
    if (change === 'quarantine') h.bridge.quarantinedSessionPaths = new Set([h.a.target.sessionPath])
    wait.resolve(h.a.state)
    expect(await pending).toBeNull()
  })

  it('keeps the real state RPC pending and propagates its original rejection', async () => {
    const h = harness(), wait = deferred<typeof h.a.state>()
    const error = new Error('unknown existing RPC')
    h.a.client.getState.mockReturnValueOnce(wait.promise)
    let settled = false
    const pending = h.bridge.getNativeConversationState(h.a.target).finally(() => { settled = true })
    await Promise.resolve()
    expect(settled).toBe(false)
    wait.reject(error)
    await expect(pending).rejects.toBe(error)
    expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
  })

  it('aborts only A, retaining its real control Promise until rejection without claiming stopped', async () => {
    const h = harness(), wait = deferred<void>()
    h.a.client.abort.mockReturnValueOnce(wait.promise)
    const pending = h.bridge.abortNativeConversation(h.a.target, 'backend-A')
    // Stop captures the original client directly, with no preceding State RPC.
    expect(h.a.client.getState).not.toHaveBeenCalled()
    expect(h.a.client.abort).toHaveBeenCalledTimes(1)
    expect(h.a.backend.busy).toBe(true)
    expect((h.a.backend as any).controlDispatchPromises.size).toBe(1)
    expect(h.b.client.abort).not.toHaveBeenCalled()
    expect(h.bridge.activeKey).toBe('B')
    const error = new Error('abort delivery unknown')
    wait.reject(error)
    await expect(pending).rejects.toBe(error)
    expect((h.a.backend as any).controlDispatchPromises.size).toBe(0)
    expect(h.a.backend.busy).toBe(true)
    expect(h.bridge.dispatchNextLocalFollowUp).not.toHaveBeenCalled()
  })

  it.each(['backend-id', 'session-id', 'owner'] as const)(
    'rejects abort for %s without issuing a control RPC', async change => {
      const h = harness()
      if (change === 'session-id') {
        await h.bridge.getNativeConversationState(h.a.target)
        h.a.client.getState.mockClear()
      }
      if (change === 'owner') h.bridge.win.isDestroyed = () => true
      const target = change === 'session-id' ? { ...h.a.target, sessionId: 'wrong' } : h.a.target
      await expect(h.bridge.abortNativeConversation(target, change === 'backend-id' ? 'backend-B' : 'backend-A')).rejects.toThrow()
      expect(h.a.client.abort).not.toHaveBeenCalled()
      expect(h.b.client.abort).not.toHaveBeenCalled()
    })

  it('allows explicit Stop without a display pre-read or ordinary failure quarantine', async () => {
    const h = harness()
    h.a.client.getState.mockRejectedValue(new Error('display read failed'))
    h.bridge.quarantinedSessionPaths = new Set([h.a.target.sessionPath])
    ;(h.a.backend as any).historyStopFailed = true
    await h.bridge.abortNativeConversation(h.a.target)
    expect(h.a.client.abort).toHaveBeenCalledTimes(1)
    expect(h.a.client.getState).not.toHaveBeenCalled()
    expect(h.b.client.abort).not.toHaveBeenCalled()
  })

  it.each(['edit', 'remove'] as const)('routes %s by exact existing backend without touching selection', async method => {
    const h = harness(), { request, run } = h.queue()
    if (method === 'edit') expect(h.bridge.editQueuedMessage(request, 1)).toMatchObject({ runId: run.id, text: 'original' })
    else await h.bridge.removeQueuedMessage(request, 1)
    expect(run.state).toBe('discarded')
    expect(h.a.backend.localFollowUps).toHaveLength(0)
    expect(h.bridge.activeKey).toBe('B')
    expect(h.a.client.getState).not.toHaveBeenCalled()
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
  })

  it('preserves retained edit recovery and rejects future revisions, wrong backend and legacy off-selection requests', () => {
    const h = harness(), { request } = h.queue()
    expect(() => h.bridge.editQueuedMessage({ ...request, queueRevision: 8 }, 1)).toThrow()
    expect(() => h.bridge.editQueuedMessage({ ...request, queueRevision: 3 }, 1)).toThrow()
    expect(() => h.bridge.editQueuedMessage({ ...request, backendId: 'backend-B' }, 1)).toThrow()
    const { backendId: _id, queueRevision: _revision, ...legacy } = request
    expect(() => h.bridge.editQueuedMessage(legacy, 1)).toThrow()
    const original = h.bridge.editQueuedMessage(request, 1)
    expect(h.bridge.editQueuedMessage({ ...request, queueRevision: 1 }, 1)).toEqual(original)
  })

  it('sends through A dispatch lease/client and retains attempted input after prompt RPC rejection', async () => {
    const h = harness(), { request, run } = h.queue()
    const wait = deferred<undefined>(), error = new Error('prompt delivery unknown')
    h.a.client.prompt.mockReturnValueOnce(wait.promise)
    const pending = h.bridge.sendQueuedMessage(request, 1)
    // Allow original state/preparation awaits to reach the original prompt RPC.
    for (let i = 0; i < 8; i++) await Promise.resolve()
    expect(h.a.client.prompt).toHaveBeenCalledWith('original', [])
    expect((h.a.backend as any).promptDispatch).toBeDefined()
    expect(h.b.client.prompt).not.toHaveBeenCalled()
    expect(h.bridge.activeKey).toBe('B')
    wait.reject(error)
    await expect(pending).rejects.toBe(error)
    expect(h.a.backend.localFollowUps).toHaveLength(0)
    expect(run.state).toBe('interrupted')
    expect(h.a.backend.busy).toBe(true)
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
  })

  it.each(['controlDispatchPromises', 'steeringDispatchPromises'])('preserves the item while real %s remain pending', async slot => {
    const h = harness(), { request, run } = h.queue(), wait = deferred<void>()
    ;(h.a.backend as any)[slot] = new Set([wait.promise])
    await expect(h.bridge.sendQueuedMessage(request, 1)).rejects.toThrow()
    expect(h.a.backend.localFollowUps.map(item => item.runId)).toEqual([run.id])
    expect(h.a.client.getState).not.toHaveBeenCalled()
    expect(h.a.client.prompt).not.toHaveBeenCalled()
    wait.resolve()
  })

  it('keeps an unsent item if its runtime becomes quarantined during state admission', async () => {
    const h = harness(), { request, run } = h.queue(), wait = deferred<typeof h.a.state>()
    h.a.client.getState.mockReturnValueOnce(wait.promise)
    const pending = h.bridge.sendQueuedMessage(request, 1)
    h.bridge.quarantinedSessionPaths = new Set([h.a.target.sessionPath])
    wait.resolve(h.a.state)
    await expect(pending).rejects.toThrow()
    expect(h.a.backend.localFollowUps.map(item => item.runId)).toEqual([run.id])
    expect(run.state).toBe('queued')
    expect(h.a.client.prompt).not.toHaveBeenCalled()
    expect(h.b.client.prompt).not.toHaveBeenCalled()
  })
})
