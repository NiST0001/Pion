import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../../src/main/agent/types'

vi.mock('electron', async (original) => ({
  ...await original<typeof import('electron')>(), app: { getPath: () => '/fixture/profile' }
}))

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

  it('rejects mismatching real session id without issuing a prompt', async () => {
    const h = harness(); h.start.resolve()
    await expect(h.bridge.prepareNativeConversation({ ...h.target, sessionId: 'wrong-id' }, () => {}))
      .rejects.toThrow('identity')
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(h.bridge.readPersistedSessionInfo).not.toHaveBeenCalled()
  })
})
