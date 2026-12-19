import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { LiveSessionProjection } from '../../../src/main/agent/live-session-state'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { BackendRecord } from '../../../src/main/agent/types'
import type { RunOperation } from '../../../src/shared/operations'
import type { ImageContent, QueuedMessagesSnapshot, QueuedMessageEditRequest, QueuedMessageEditResult, SessionEntriesPage, SessionHistoryIndex, SessionInfo, WireEntry, WireEvent, WireEventInput, WireMessage } from '../../../src/shared/types'
import { RunStore } from '../../../src/main/run-store'
import { SessionListCache } from '../../../src/main/agent/session-list-cache'
import { PendingRequestStore } from '../../../src/main/agent/pending-requests'
import { TOOL_PERMISSION_MARKER } from '../../../src/main/tool-permissions'
import { SUBAGENT_SESSION_WIDGET_KEY } from '../../../src/shared/subagent-sessions'

const nativeEventChannel = 'pion:agent-event'

function messageOf(event: WireEventInput): WireMessage {
  if (event.type !== 'message_start' && event.type !== 'message_end') throw new Error('Expected a message lifecycle event')
  return (event as Extract<WireEvent, { type: 'message_start' | 'message_end' }>).message
}

type Disposition = 'started' | 'queued' | 'handled'
interface BridgeHarness {
  abort(): Promise<void>
  send(message: string, images?: ImageContent[], assertPrepared?: () => void, onAccepted?: () => void, onInvoked?: () => void): Promise<void>
  queue(message: string, images?: ImageContent[], assertPrepared?: () => void, onAccepted?: () => void, onInvoked?: () => void): Promise<void>
  getRunRecoveryCandidates: AgentBridge['getRunRecoveryCandidates']
  resumeRun(runId: string): Promise<RunOperation>
  startVerificationRepair(sessionPath: string, cwd: string, message: string): Promise<RunOperation | null>
  sendQueuedMessage(request: QueuedMessageEditRequest, ownerId: number,
    nativeGuard?: { sessionId: string; assertCurrent: () => void }): Promise<void>
  moveQueuedMessage(request: QueuedMessageEditRequest, destination: string, ownerId: number): Promise<void>
  removeQueuedMessage(request: QueuedMessageEditRequest, ownerId: number): Promise<void>
  queuedMessageImage: AgentBridge['queuedMessageImage']
  editQueuedMessage(request: QueuedMessageEditRequest, ownerId: number): QueuedMessageEditResult
  dispatchNextLocalFollowUp(backend: BackendRecord): void
  projectedQueueSnapshot(backend: BackendRecord): QueuedMessagesSnapshot
  pushQueueSnapshot(backend: BackendRecord): void
  restoreQueuedRuns(backend: BackendRecord): void
  prepareQueuedRunForDispatch(backend: BackendRecord, runId: string): void
  createRun(backend: BackendRecord, state: null, message: string, images: [], kind: 'follow-up', phase: 'queued'): RunOperation
  activeKey: string
  activeSessionPath?: string
  sessionSelectionGeneration: number
  historyRevision: number
  getSessionInfo(): Promise<SessionInfo | null>
  getEntriesPage(before?: number, limit?: number, sessionPath?: string): Promise<SessionEntriesPage | null>
  getHistoryIndex(sessionPath?: string): Promise<SessionHistoryIndex | null>
}
const roots: string[] = []
afterEach(async () => {
  vi.useRealTimers()
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

async function harness() {
  const root = await mkdtemp(join(tmpdir(), 'pion-send-queue-'))
  roots.push(root)
  const runStore = new RunStore(join(root, 'runs.json'))
  await runStore.load()
  const state = { sessionId: 'session-1', isStreaming: false, isCompacting: false, messageCount: 1, pendingMessageCount: 0 }
  let listener: (event: unknown) => void = () => undefined
  const getState = vi.fn(async () => state)
  const prompt = vi.fn(async (): Promise<Disposition> => 'started')
  const steer = vi.fn(async (): Promise<'queued' | 'handled'> => 'queued')
  const backend = {
    key: 'backend-1', cwd: root, phase: 'running', busy: false, compacting: false,
    // Most dispatcher fixtures model an already proven normal settle.
    modePrimed: 'build', pendingRunIds: [], localFollowUps: [], queueAutoReady: true,
    client: { getState, prompt, steer, onEvent: vi.fn((callback: (event: unknown) => void) => { listener = callback }) },
    startPromise: Promise.resolve()
  } as unknown as BackendRecord
  const pool = new Map([[backend.key, backend]])
  const wireSend = vi.fn()
  const ensureActiveBackend = vi.fn(async () => backend)
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    activeKey: backend.key, activeCwd: root, runStore,
    sessionSelectionGeneration: 0, historyRevision: 0, yoloSessions: new Set(),
    policyPendingScopes: new Map(), policySessionGrants: new WeakMap(), policyEpoch: {},
    win: { webContents: { id: 7, send: wireSend } },
    backendPool: pool, desiredModes: new Map([[backend.key, 'build']]),
    sessionCompletedListeners: new Set(), runCompletedListeners: new Set(), unreadSessionPaths: new Set(),
    ensureActiveBackend,
    syncBackendSession: vi.fn(async () => undefined), pushSessionInfo: vi.fn(async () => undefined),
    refreshSidebarSessions: vi.fn(async () => undefined), pushRunCheckpoint: vi.fn(),
    refreshRunCheckpoint: vi.fn(async () => undefined), pushRunningSessionPaths: vi.fn(),
    setActiveBackendStatus: vi.fn(), resetRunCheckpoint: vi.fn()
  })
  bridge.attachBackendEvents(backend)
  const api = bridge as BridgeHarness
  const addQueued = (text: string) => {
    const run = api.createRun(backend, null, text, [], 'follow-up', 'queued')
    backend.localFollowUps!.push({ runId: run.id, text, images: [] })
    return run
  }
  const emit = (type: string, fields: Record<string, unknown> = {}) => listener({ type, ...fields })
  const runs = () => runStore.list({ limit: 100 })
  return { bridge: api, backend, pool, state, runStore, getState, prompt, steer, emit, addQueued, runs, wireSend, ensureActiveBackend }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((accept, decline) => { resolve = accept; reject = decline })
  return { promise, resolve, reject }
}

// Flush only in-memory microtasks in the written tests; never launch a real backend.
async function dispatchGap() {
  for (let index = 0; index < 12; index += 1) await Promise.resolve()
}

describe('AgentBridge native send acceptance', () => {
  it('captures existing state without startup and fences dispatch after selection changes', async () => {
    const h = await harness()
    const sessionPath = join(h.backend.cwd, 'existing.jsonl')
    h.backend.sessionPath = sessionPath
    Object.assign(h.state, { sessionFile: sessionPath })
    h.bridge.activeSessionPath = sessionPath
    h.bridge.projectedQueueSnapshot(h.backend)
    Object.assign(h.bridge, {
      getProjectTrust: vi.fn(() => ({ decision: 'trusted' })),
      sessionInfoSnapshots: new WeakMap([[h.backend, { info: { sessionId: h.state.sessionId } }]])
    })
    const bridge = h.bridge as unknown as AgentBridge
    const lease = await bridge.captureNativeConversationSend({ cwd: h.backend.cwd, sessionPath,
      sessionId: h.state.sessionId, selectionRevision: 1 }, () => undefined)
    expect(lease.info.sessionFile).toBe(sessionPath)
    expect(lease.mode).toBe('build')
    expect(lease.tracksSendInvocation).toBe(true)
    expect(h.getState).toHaveBeenCalledTimes(1)
    expect(h.ensureActiveBackend).not.toHaveBeenCalled()
    h.bridge.sessionSelectionGeneration++
    expect(() => lease.dispatch('send', 'retired input', [], vi.fn())).toThrow('send retired')
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it.each(['send', 'queue'] as const)('reports no %s invocation when its original guard rejects', async kind => {
    const h = await harness()
    const invoked = vi.fn(), accepted = vi.fn()
    await expect(h.bridge[kind]('guarded input', [], () => { throw new Error('retired') }, accepted, invoked)).rejects.toThrow('retired')
    expect(invoked).not.toHaveBeenCalled()
    expect(accepted).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it.each(['send', 'queue', 'steer'] as const)('reports the actual %s invocation before a rejected RPC receipt', async kind => {
    const h = await harness()
    const invoked = vi.fn(), accepted = vi.fn()
    const rpc = kind === 'steer' ? h.steer : h.prompt
    if (kind === 'steer') h.state.isStreaming = true
    rpc.mockImplementation(() => {
      expect(invoked).toHaveBeenCalledTimes(1)
      throw new Error('RPC receipt missing')
    })
    await expect(h.bridge[kind === 'queue' ? 'queue' : 'send']('input', [], () => undefined, accepted, invoked)).rejects.toThrow('RPC receipt missing')
    expect(accepted).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it.each(['send', 'queue'] as const)('records %s SDK acceptance before optional session refresh fails', async kind => {
    const h = await harness()
    const accepted = vi.fn()
    const refreshError = new Error('metadata refresh failed')
    Object.assign(h.bridge, { syncBackendSession: vi.fn(async () => { throw refreshError }) })
    await expect(h.bridge[kind]('accepted input', [], () => undefined, accepted)).rejects.toBe(refreshError)
    expect(h.ensureActiveBackend).not.toHaveBeenCalled()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(accepted).toHaveBeenCalledTimes(1)
    await h.runStore.shutdown()
  })

  it('records local queue capture before publication fails', async () => {
    const h = await harness()
    h.backend.busy = true
    const accepted = vi.fn()
    Object.assign(h.bridge, { pushQueueSnapshot: vi.fn(() => { throw new Error('publication failed') }) })
    await expect(h.bridge.queue('queued input', [], () => undefined, accepted)).rejects.toThrow('publication failed')
    expect(h.backend.localFollowUps).toHaveLength(1)
    expect(accepted).toHaveBeenCalledTimes(1)
    expect(h.getState).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it.each([false, true])('starts the captured task using the ordinary send lease (streaming=%s)', async streaming => {
    const h = await harness()
    const sessionPath = join(h.backend.cwd, 'task.jsonl')
    const target = { cwd: h.backend.cwd, sessionId: h.state.sessionId, sessionPath, selectionRevision: 1 }
    const liveState = new LiveSessionProjection()
    const { backendId } = liveState
    h.state.isStreaming = streaming
    Object.assign(h.backend, { sessionPath, liveState })
    const message = '请开始执行任务 #3：检查列表'
    const runDesktop = vi.fn(async () => message)
    const bridge = Object.assign(h.bridge, { activeSessionPath: sessionPath,
      getProjectTrust: () => ({ decision: 'trusted' }),
      policyPipes: new Map([[h.backend.client, { runDesktop }]]),
      querySessionInfo: async () => ({ sessionId: target.sessionId, sessionFile: sessionPath })
    }) as unknown as AgentBridge
    const task = { action: 'start', id: 3 } as const
    await bridge.editNativeTask(target, backendId, task, () => {})
    expect(runDesktop).toHaveBeenCalledWith(expect.objectContaining({ name: 'task-edit', task, sessionPath }))
    expect((streaming ? h.steer : h.prompt).mock.calls[0]).toContain(message)
    expect(streaming ? h.prompt : h.steer).not.toHaveBeenCalled()
    await expect(bridge.editNativeTask(target, 'old', task, () => {})).rejects.toThrow()
    expect(runDesktop).toHaveBeenCalledTimes(1)
    await h.runStore.shutdown()
  })

  it('records direct steering receipt before refresh, preserving unknown RPC rejection', async () => {
    const h = await harness()
    h.state.isStreaming = true
    const accepted = vi.fn()
    Object.assign(h.bridge, { syncBackendSession: vi.fn(async () => { throw new Error('refresh failed') }) })
    await expect(h.bridge.send('steer input', [], () => undefined, accepted)).rejects.toThrow('refresh failed')
    expect(accepted).toHaveBeenCalledTimes(1)
    h.steer.mockRejectedValueOnce(new Error('RPC result unknown'))
    await expect(h.bridge.send('unknown steer', [], () => undefined, accepted)).rejects.toThrow('RPC result unknown')
    expect(accepted).toHaveBeenCalledTimes(1)
    await h.runStore.shutdown()
  })

  it('keeps rejected prompt acceptance unknown', async () => {
    const h = await harness()
    const accepted = vi.fn()
    h.prompt.mockRejectedValueOnce(new Error('RPC result unknown'))
    await expect(h.bridge.send('unknown prompt', [], () => undefined, accepted)).rejects.toThrow('RPC result unknown')
    expect(accepted).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })
})

describe('AgentBridge inactive queue publication', () => {
  it('previews only the identified queued run without taking its original images', async () => {
    const h = await harness()
    const sessionFile = join(h.backend.cwd, 'preview.jsonl')
    h.backend.sessionPath = sessionFile
    const first = h.addQueued('same')
    const second = h.addQueued('')
    const images: ImageContent[] = ['first-original', 'second-original'].map(data => ({ type: 'image', mimeType: 'image/png', data }))
    h.runStore.update(second.id, run => { run.prompt.images = images })
    h.emit('queue_update', { steering: ['same'], followUp: ['same'] })
    const snapshot = h.wireSend.mock.calls[0][1] as QueuedMessagesSnapshot
    expect(snapshot.followUp).toEqual(['same', 'same', ''])
    expect(snapshot.followUpImageCounts).toEqual([0, 0, 2])
    expect(JSON.stringify(snapshot)).not.toContain('original')
    const { cwd, backendId, revision } = snapshot.queueScope!
    const request = { cwd, sessionFile, backendId, queueRevision: revision, runId: second.id }
    expect(h.bridge.queuedMessageImage(request, 7, 1)).toEqual(images[1])
    expect(() => h.bridge.queuedMessageImage({ ...request, runId: first.id }, 7, 0)).toThrow()
    expect(() => h.bridge.queuedMessageImage({ ...request, backendId: 'other' }, 7, 0)).toThrow()
    expect(h.backend.localFollowUps?.map(row => row.runId)).toEqual([first.id, second.id])
    expect(h.backend.queueRevision).toBe(revision)
    expect(h.bridge.editQueuedMessage(request, 7).images).toEqual(images)
    expect(() => h.bridge.queuedMessageImage(request, 7, 0)).toThrow()
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it('moves local rows by run identity and rejects the stale source revision', async () => {
    const h = await harness()
    const sessionPath = join(h.backend.cwd, 'move.jsonl')
    h.backend.sessionPath = sessionPath
    const a = h.addQueued('same')
    const b = h.addQueued('same')
    const c = h.addQueued('last')
    h.emit('queue_update', { steering: [], followUp: [] })
    const scope = (h.wireSend.mock.calls[0][1] as QueuedMessagesSnapshot).queueScope!
    const request = { cwd: scope.cwd, sessionFile: sessionPath, runId: a.id, backendId: scope.backendId, queueRevision: scope.revision }
    await h.bridge.moveQueuedMessage(request, c.id, 7)
    expect(h.backend.localFollowUps?.map(row => row.runId)).toEqual([b.id, c.id, a.id])
    expect(h.backend.pendingRunIds).toEqual([b.id, c.id, a.id])
    await expect(h.bridge.moveQueuedMessage(request, b.id, 7)).rejects.toThrow()
    await h.runStore.shutdown()
  })
  it('publishes local removal with the next SDK queue revision and the inactive backend scope', async () => {
    const h = await harness()
    const sessionPath = join(h.backend.cwd, 'background.jsonl')
    h.backend.sessionPath = sessionPath
    const run = h.addQueued('remove me')
    const remaining = h.addQueued('keep me')
    Object.assign(h.bridge, { host: { nativeScopedEvents: true }, activeKey: 'backend-B',
      activeCwd: join(h.backend.cwd, 'other'), activeSessionPath: join(h.backend.cwd, 'other.jsonl') })
    h.emit('queue_update', { steering: [], followUp: [] })
    const before = h.wireSend.mock.calls[0][1] as QueuedMessagesSnapshot
    const scope = before.queueScope!
    expect(scope).toMatchObject({ backendId: h.backend.liveState!.backendId, cwd: h.backend.cwd, sessionPath })
    await h.bridge.removeQueuedMessage({ cwd: scope.cwd, sessionFile: sessionPath, runId: run.id,
      backendId: scope.backendId, queueRevision: scope.revision }, 7)
    expect(h.wireSend).toHaveBeenCalledTimes(2)
    expect(h.wireSend.mock.calls[1]).toEqual([nativeEventChannel, {
      type: 'queue_update', steering: [], followUp: ['keep me'], followUpRunIds: [remaining.id],
      nativeFollowUpCount: 0, admissionErrors: [], queueScope: { ...scope, revision: scope.revision + 1 }
    }])
    expect(h.bridge.activeKey).toBe('backend-B')
    expect(h.ensureActiveBackend).not.toHaveBeenCalled()
    expect(h.getState).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it.each(['Electron', 'readonly', 'closing', 'foreign client', 'retired backend'] as const)(
    'keeps an inactive local snapshot private for %s', async condition => {
      const h = await harness()
      h.backend.sessionPath = join(h.backend.cwd, 'background.jsonl')
      const before = h.bridge.projectedQueueSnapshot(h.backend)
      h.bridge.activeKey = 'backend-B'
      if (condition !== 'Electron') Object.assign(h.bridge, { host: { nativeScopedEvents: condition !== 'readonly' } })
      if (condition === 'closing') Object.assign(h.bridge, { hostServicesClosing: true })
      if (condition === 'foreign client') h.backend.client = {} as BackendRecord['client']
      if (condition === 'retired backend') h.pool.delete(h.backend.key)
      h.bridge.pushQueueSnapshot(h.backend)
      expect(h.wireSend).not.toHaveBeenCalled()
      expect(h.backend.queueRevision).toBe(before.queueScope!.revision)
      await h.runStore.shutdown()
    }
  )
})

describe('AgentBridge queue draft retrieval', () => {
  it('fences native edits by backend/revision, permits exact retained-run recovery, and rejects future revisions', async () => {
    const h = await harness()
    h.backend.sessionPath = join(h.backend.cwd, 'native-session.jsonl')
    const run = h.addQueued('native original')
    const snapshot = h.bridge.projectedQueueSnapshot(h.backend)
    const fence = { cwd: h.backend.cwd, sessionFile: h.backend.sessionPath, runId: run.id, backendId: snapshot.queueScope!.backendId,
      queueRevision: snapshot.queueScope!.revision }
    expect(() => h.bridge.editQueuedMessage({ ...fence, backendId: 'other' }, 7)).toThrow()
    expect(() => h.bridge.editQueuedMessage({ ...fence, queueRevision: fence.queueRevision - 1 }, 7)).toThrow()
    expect(h.backend.localFollowUps).toHaveLength(1)
    expect(h.bridge.editQueuedMessage(fence, 7)).toEqual({ runId: run.id, text: 'native original', images: [] })
    expect(h.bridge.editQueuedMessage(fence, 7)).toEqual({ runId: run.id, text: 'native original', images: [] })
    expect(() => h.bridge.editQueuedMessage({ ...fence, queueRevision: h.backend.queueRevision! + 1 }, 7)).toThrow()
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it('retrieves the exact queued native text beyond the former 12000-character limit without prompting', async () => {
    const h = await harness()
    h.backend.sessionPath = join(h.backend.cwd, 'native-session.jsonl')
    const text = 'x'.repeat(12001)
    const run = h.addQueued(text)
    const snapshot = h.bridge.projectedQueueSnapshot(h.backend)
    expect(h.bridge.editQueuedMessage({ cwd: h.backend.cwd, sessionFile: h.backend.sessionPath, runId: run.id,
      backendId: snapshot.queueScope!.backendId, queueRevision: snapshot.queueScope!.revision }, 7)).toEqual({ runId: run.id, text, images: [] })
    expect(h.backend.localFollowUps).toEqual([])
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it.each(['image-count', 'webp'])('retrieves the original queued native payload without a %s gate', async reason => {
    const h = await harness()
    h.backend.sessionPath = join(h.backend.cwd, 'native-session.jsonl')
    const text = 'original'
    const run = h.addQueued(text)
    const images = reason === 'image-count'
      ? Array.from({ length: 33 }, (): ImageContent => ({ type: 'image', mimeType: 'image/png', data: 'aW1hZ2U=' }))
      : [{ type: 'image' as const, mimeType: 'image/webp', data: 'original-image' }]
    h.runStore.update(run.id, value => { value.prompt.images = images })
    const snapshot = h.bridge.projectedQueueSnapshot(h.backend)
    expect(h.bridge.editQueuedMessage({ cwd: h.backend.cwd, sessionFile: h.backend.sessionPath, runId: run.id,
      backendId: snapshot.queueScope!.backendId, queueRevision: snapshot.queueScope!.revision }, 7)).toEqual({ runId: run.id, text, images })
    expect(h.backend.localFollowUps).toEqual([])
    expect(h.runStore.get(run.id)).toMatchObject({ state: 'discarded', stopReason: 'queue-edited' })
    expect(h.runStore.get(run.id)?.prompt).toEqual({ message: text, images })
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })
  it('prepares an unsent queued run synchronously without inserting a synthetic microtask', async () => {
    const h = await harness()
    const run = h.addQueued('queued')
    expect(h.bridge.prepareQueuedRunForDispatch(h.backend, run.id)).toBeUndefined()
    expect(h.runStore.get(run.id)).toMatchObject({ state: 'dispatching', usageBackendId: h.backend.usageBackendId })
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.getState).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('takes root images in order by real id after queue positions drift without dispatching other items', async () => {
    const h = await harness()
    const first = h.addQueued('same')
    const second = h.addQueued('same')
    const images = [
      { type: 'image' as const, data: 'first-original', mimeType: 'image/png' },
      { type: 'image' as const, data: 'second-original', mimeType: 'image/jpeg' }
    ]
    h.runStore.update(second.id, (run) => { run.prompt.images = images; run.usageBackendId = 'old-actor' })
    h.backend.localFollowUps![1].images = [] // projection is not the attachment source
    h.backend.queueAutoReady = false
    const scope = { cwd: h.backend.cwd, sessionFile: h.backend.sessionPath }
    h.bridge.editQueuedMessage({ ...scope, runId: first.id }, 7)
    const payload = h.bridge.editQueuedMessage({ ...scope, runId: second.id }, 7)
    expect(payload).toEqual({ runId: second.id, text: 'same', images })
    expect(payload.images).not.toBe(images)
    expect(payload.images[0]).not.toBe(images[0])
    expect(h.backend.localFollowUps).toEqual([])
    expect(h.backend.pendingRunIds).not.toContain(second.id)
    expect(h.backend.queueAutoReady).toBe(false)
    expect(h.runStore.get(second.id)?.state).toBe('discarded')
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    expect(h.getState).not.toHaveBeenCalled()
    // A lost IPC response can be retried without restoring the item to dispatch.
    expect(h.bridge.editQueuedMessage({ ...scope, runId: second.id }, 7)).toEqual(payload)
    expect(h.backend.localFollowUps).toEqual([])
    await h.runStore.flush()
  })

  it('rejects wrong owner/scope, native identities, attempted runs and items already shifted for dispatch', async () => {
    const h = await harness()
    const run = h.addQueued('same')
    const request = { runId: run.id, cwd: h.backend.cwd }
    expect(() => h.bridge.editQueuedMessage(request, 8)).toThrow()
    expect(() => h.bridge.editQueuedMessage({ ...request, cwd: '/other' }, 7)).toThrow()
    expect(() => h.bridge.editQueuedMessage({ ...request, sessionFile: '/other.jsonl' }, 7)).toThrow()
    expect(() => h.bridge.editQueuedMessage({ ...request, runId: 'native' }, 7)).toThrow()
    h.bridge.activeKey = 'other-backend'
    expect(() => h.bridge.editQueuedMessage(request, 7)).toThrow()
    h.bridge.activeKey = h.backend.key
    h.runStore.update(run.id, (current) => { current.dispatchedAt = 1 })
    expect(() => h.bridge.editQueuedMessage(request, 7)).toThrow()
    h.runStore.update(run.id, (current) => { current.dispatchedAt = undefined })
    const item = h.backend.localFollowUps!.shift()!
    expect(() => h.bridge.editQueuedMessage(request, 7)).toThrow()
    h.backend.localFollowUps!.push(item)
    h.runStore.update(run.id, (current) => { current.state = 'running' })
    expect(() => h.bridge.editQueuedMessage(request, 7)).toThrow()
    expect(h.backend.localFollowUps).toHaveLength(1)
    expect(h.prompt).not.toHaveBeenCalled()
  })
})

describe.each(['sendQueuedMessage', 'removeQueuedMessage'] as const)('AgentBridge %s identity', action => {
  it.each(['owner', 'cwd', 'session', 'active session'] as const)('rejects a wrong %s without changing any queued run', async mismatch => {
    const h = await harness()
    h.backend.sessionPath = join(h.backend.cwd, 'session.jsonl')
    h.bridge.activeSessionPath = h.backend.sessionPath
    const run = h.addQueued('same')
    const request = { runId: run.id, cwd: run.cwd, sessionFile: run.sessionPath }
    if (mismatch === 'cwd') request.cwd = join(h.backend.cwd, 'other')
    if (mismatch === 'session') request.sessionFile = join(h.backend.cwd, 'other.jsonl')
    if (mismatch === 'active session') h.bridge.activeSessionPath = join(h.backend.cwd, 'other.jsonl')
    const before = h.runs()
    const pending = [...h.backend.pendingRunIds]
    await expect(h.bridge[action](request, mismatch === 'owner' ? 8 : 7)).rejects.toThrow()
    expect(h.runs()).toEqual(before)
    expect(h.backend.pendingRunIds).toEqual(pending)
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([run.id])
    expect(h.ensureActiveBackend).not.toHaveBeenCalled()
    expect(h.getState).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('keeps the captured B identity after A leaves its earlier queue position', async () => {
    const h = await harness()
    h.backend.queueAutoReady = false
    const a = h.addQueued('A')
    const b = h.addQueued('B')
    const c = h.addQueued('C')
    const requestA = { runId: a.id, cwd: a.cwd, sessionFile: a.sessionPath }
    const requestB = { runId: b.id, cwd: b.cwd, sessionFile: b.sessionPath }
    await h.bridge.removeQueuedMessage(requestA, 7)
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([b.id, c.id])
    await h.bridge[action](requestB, 7)
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([c.id])
    expect(h.runStore.get(a.id)?.state).toBe('discarded')
    expect(h.runStore.get(b.id)?.state).toBe(action === 'sendQueuedMessage' ? 'dispatching' : 'discarded')
    expect(h.runStore.get(c.id)?.state).toBe('queued')
    if (action === 'sendQueuedMessage') {
      expect(h.backend.activeRunId).toBe(b.id)
      expect(h.prompt).toHaveBeenCalledExactlyOnceWith('B', [])
    } else expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('rejects an already sent B request while preserving the new C at that position', async () => {
    const h = await harness()
    h.backend.queueAutoReady = false
    const a = h.addQueued('A')
    const b = h.addQueued('B')
    const c = h.addQueued('C')
    const requestB = { runId: b.id, cwd: b.cwd, sessionFile: b.sessionPath }
    await h.bridge.removeQueuedMessage({ runId: a.id, cwd: a.cwd, sessionFile: a.sessionPath }, 7)
    await h.bridge.sendQueuedMessage(requestB, 7)
    const before = h.runs()
    const pending = [...h.backend.pendingRunIds]
    await expect(h.bridge[action](requestB, 7)).rejects.toThrow('排队消息已被发送或移除')
    expect(h.runs()).toEqual(before)
    expect(h.backend.pendingRunIds).toEqual(pending)
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([c.id])
    expect(h.runStore.get(c.id)?.state).toBe('queued')
    expect(h.backend.activeRunId).toBe(b.id)
    expect(h.prompt).toHaveBeenCalledExactlyOnceWith('B', [])
    expect(h.getState).toHaveBeenCalledTimes(1)
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('selects the second real run when both messages have identical text', async () => {
    const h = await harness()
    h.backend.queueAutoReady = false
    const first = h.addQueued('same')
    const second = h.addQueued('same')
    await h.bridge[action]({ runId: second.id, cwd: second.cwd, sessionFile: second.sessionPath }, 7)
    expect(h.runStore.get(first.id)).toEqual(first)
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([first.id])
    expect(h.runStore.get(second.id)?.state).toBe(action === 'sendQueuedMessage' ? 'dispatching' : 'discarded')
    if (action === 'sendQueuedMessage') {
      expect(h.backend.activeRunId).toBe(second.id)
      expect(h.prompt).toHaveBeenCalledExactlyOnceWith('same', [])
    } else expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('rejects a missing backend without starting one or consuming the local draft', async () => {
    const h = await harness()
    const run = h.addQueued('unsent')
    const request = { runId: run.id, cwd: run.cwd, sessionFile: run.sessionPath }
    h.pool.clear()
    await expect(h.bridge[action](request, 7)).rejects.toThrow('会话已切换')
    expect(h.ensureActiveBackend).not.toHaveBeenCalled()
    expect(h.pool.size).toBe(0)
    expect(h.runStore.get(run.id)).toEqual(run)
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([run.id])
    expect(h.getState).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.flush()
  })
})

describe('AgentBridge guarded native queue send', () => {
  async function setup() {
    const h = await harness()
    const sessionFile = h.backend.sessionPath = join(h.backend.cwd, 'session.jsonl')
    h.bridge.activeSessionPath = sessionFile
    const state = { ...h.state, sessionFile, model: { id: 'fake-model', provider: 'fake-provider' } }
    h.getState.mockResolvedValue(state)
    Object.assign(h.bridge, { getProjectTrust: () => ({ decision: 'trusted' }) })
    const first = h.addQueued('first'), selected = h.addQueued('selected'), last = h.addQueued('last')
    const scope = h.bridge.projectedQueueSnapshot(h.backend).queueScope!
    const request = { runId: selected.id, cwd: h.backend.cwd, sessionFile,
      backendId: scope.backendId, queueRevision: scope.revision }
    const guard = { sessionId: state.sessionId, assertCurrent: vi.fn() }
    return { ...h, state, first, selected, last, request, guard }
  }

  it('rejects retired authority after a streaming state read without steering', async () => {
    const h = await setup()
    h.backend.busy = true
    const reading = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(reading.promise)
    const sending = h.bridge.sendQueuedMessage(h.request, 7, h.guard)
    const rejected = expect(sending).rejects.toThrow('selection retired')
    h.guard.assertCurrent.mockImplementation(() => { throw new Error('selection retired') })
    reading.resolve({ ...h.state, isStreaming: true })
    await rejected
    expect(h.steer).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.runStore.get(h.selected.id)).toEqual(h.selected)
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([h.first.id, h.selected.id, h.last.id])
    await h.runStore.flush()
  })

  it('rechecks revoked authority after awaited mode preparation without sending the row', async () => {
    const h = await setup()
    h.backend.modePrimed = 'plan'
    const mode = deferred<Disposition>()
    h.prompt.mockReturnValueOnce(mode.promise)
    const sending = h.bridge.sendQueuedMessage(h.request, 7, h.guard)
    const rejected = expect(sending).rejects.toThrow('selection retired')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledExactlyOnceWith('/plan exit')
    h.guard.assertCurrent.mockImplementation(() => { throw new Error('selection retired') })
    mode.resolve('handled')
    await rejected
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.steer).not.toHaveBeenCalled()
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([h.first.id, h.selected.id, h.last.id])
    expect(h.runStore.get(h.selected.id)).toMatchObject({ state: 'queued' })
    expect(h.runStore.get(h.selected.id)?.dispatchedAt).toBeUndefined()
    await h.runStore.flush()
  })

  it.each(['sessionId', 'sessionFile', 'model'] as const)('rejects invalid live %s before invoking anything', async field => {
    const h = await setup()
    const state = field === 'model' ? { ...h.state, model: undefined } : { ...h.state, [field]: 'other' }
    h.getState.mockResolvedValueOnce(state)
    await expect(h.bridge.sendQueuedMessage(h.request, 7, h.guard)).rejects.toThrow(
      field === 'model' ? 'live model' : 'session identity')
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    expect(h.runStore.get(h.selected.id)).toEqual(h.selected)
    expect(h.backend.pendingRunIds).toEqual([h.first.id, h.selected.id, h.last.id])
    await h.runStore.flush()
  })

  it('keeps the selected row in FIFO when automatic dispatch wins the state-read race', async () => {
    const h = await setup()
    const reading = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(reading.promise)
    const sending = h.bridge.sendQueuedMessage(h.request, 7, h.guard)
    const rejected = expect(sending).rejects.toThrow()
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await h.backend.localQueueDispatchPromise
    const appended = h.addQueued('appended')
    reading.resolve(h.state)
    await rejected
    expect(h.prompt).toHaveBeenCalledExactlyOnceWith('first', [])
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([h.selected.id, h.last.id, appended.id])
    expect(h.backend.pendingRunIds).toEqual([h.selected.id, h.last.id, appended.id])
    expect(h.runStore.get(h.selected.id)).toEqual(h.selected)
    await h.runStore.flush()
  })
})

describe('AgentBridge bounded queue admission notices', () => {
  it.each(['state', 'preparation'] as const)('projects only the failed real run after %s failure, without raw diagnostics or busy retries', async source => {
    const h = await harness()
    const first = h.addQueued('same'), second = h.addQueued('same')
    const secret = 'Bearer private-token; <script>secret()</script>\n' + 'diagnostic'.repeat(30_000)
    if (source === 'state') h.getState.mockRejectedValueOnce(new Error(secret))
    else vi.spyOn(h.bridge, 'prepareQueuedRunForDispatch').mockImplementationOnce(() => { throw new Error(secret) })
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await h.backend.localQueueDispatchPromise
    const pushed = h.wireSend.mock.calls.map(call => call[1]).filter(event => event?.type === 'queue_update').at(-1)
    const snapshot = h.bridge.projectedQueueSnapshot(h.backend)
    const errors = [{ runId: first.id, code: 'admission-failed' }]
    expect(snapshot).toMatchObject({ followUp: ['same', 'same'], followUpRunIds: [first.id, second.id], admissionErrors: errors,
      queueScope: { cwd: first.cwd, backendId: h.backend.liveState?.backendId } })
    expect(pushed.admissionErrors).toEqual(errors)
    expect(JSON.stringify(snapshot)).not.toContain('private-token')
    expect(JSON.stringify(pushed)).not.toContain('diagnostic')
    expect(h.runStore.get(first.id)?.error).toBe(secret)
    expect((await h.bridge.getSessionInfo())?.queuedMessages?.admissionErrors).toEqual(errors)
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await dispatchGap()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    expect(h.getState).toHaveBeenCalledTimes(2) // one explicit STATE read, no dispatcher retry
    await h.runStore.flush()
  })

  it.each(['edit', 'remove', 'prompt', 'steer'] as const)('retires the exact notice and ledger error after %s', async action => {
    const h = await harness()
    const run = h.addQueued('same'), other = h.addQueued('same')
    h.getState.mockRejectedValueOnce(new Error('private state failure'))
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await h.backend.localQueueDispatchPromise
    expect(h.bridge.projectedQueueSnapshot(h.backend).admissionErrors).toHaveLength(1)
    const request = { runId: run.id, cwd: run.cwd, sessionFile: run.sessionPath }
    if (action === 'edit') h.bridge.editQueuedMessage(request, 7)
    else if (action === 'remove') await h.bridge.removeQueuedMessage(request, 7)
    else {
      if (action === 'steer') { h.state.isStreaming = true; h.backend.busy = true }
      await h.bridge.sendQueuedMessage(request, 7)
    }
    expect(h.bridge.projectedQueueSnapshot(h.backend).admissionErrors).toEqual([])
    expect(h.runStore.get(run.id)?.error).toBeUndefined()
    expect(h.backend.localFollowUps?.map(item => item.runId)).toEqual([other.id])
    expect(h.runStore.get(other.id)?.state).toBe('queued')
    expect(h.prompt).toHaveBeenCalledTimes(action === 'prompt' ? 1 : 0)
    expect(h.steer).toHaveBeenCalledTimes(action === 'steer' ? 1 : 0)
    await h.runStore.flush()
  })

  it.each(['cwd', 'session', 'client'] as const)('retires a notice after its %s identity changes, including A-B-A', async field => {
    const h = await harness()
    const run = h.addQueued('same')
    h.getState.mockRejectedValueOnce(new Error('private'))
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await h.backend.localQueueDispatchPromise
    expect(h.bridge.projectedQueueSnapshot(h.backend).admissionErrors).toHaveLength(1)
    const previousClient = h.backend.client
    if (field === 'client') h.backend.client = { ...previousClient } as BackendRecord['client']
    else h.runStore.update(run.id, current => {
      if (field === 'cwd') current.cwd = '/other'
      else current.sessionPath = '/other/session.jsonl'
    })
    expect(h.bridge.projectedQueueSnapshot(h.backend).admissionErrors).toEqual([])
    h.backend.client = previousClient
    h.runStore.update(run.id, current => { current.cwd = run.cwd; current.sessionPath = run.sessionPath })
    expect(h.bridge.projectedQueueSnapshot(h.backend).admissionErrors).toEqual([])
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it.each(['backend', 'client', 'generation', 'run'] as const)('rejects a late state failure after a display timeout and %s replacement', async replacement => {
    const h = await harness()
    const run = h.addQueued('same')
    const receipt = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(receipt.promise)
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    const dispatch = h.backend.localQueueDispatchPromise!
    vi.useFakeTimers()
    const display = Promise.race([dispatch.then(() => 'settled'), new Promise<string>(resolve => setTimeout(() => resolve('timeout'), 100))])
    await vi.advanceTimersByTimeAsync(100)
    expect(await display).toBe('timeout')
    expect(h.backend.localQueueDispatchPromise).toBe(dispatch)
    if (replacement === 'backend') h.pool.set(h.backend.key, { ...h.backend })
    else if (replacement === 'client') h.backend.client = { ...h.backend.client } as BackendRecord['client']
    else if (replacement === 'generation') h.emit('compaction_start')
    else h.runStore.update(run.id, current => { current.state = 'discarded' })
    receipt.reject(new Error('private late diagnostic'))
    await dispatch
    expect(h.bridge.projectedQueueSnapshot(h.backend).admissionErrors).toEqual([])
    expect(h.runStore.get(run.id)?.error).toBeUndefined()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('binds each queued run once and restores only its session without cloning the full list', async () => {
    const h = await harness()
    const queued = h.addQueued('first')
    const path = join(h.backend.cwd, 'session.jsonl')
    const update = vi.spyOn(h.runStore, 'update')
    const bridge = h.bridge as BridgeHarness & { updateRunSession(b: BackendRecord, path: string, id: string): void }
    bridge.updateRunSession(h.backend, path, 'session')
    bridge.updateRunSession(h.backend, path, 'session')
    expect(update).toHaveBeenCalledTimes(1)
    expect(h.runStore.get(queued.id)).toMatchObject({ sessionPath: path, sessionId: 'session' })
    h.backend.sessionPath = join(h.backend.cwd, 'other.jsonl')
    h.addQueued('other')
    h.backend.sessionPath = path
    h.backend.pendingRunIds = []
    h.backend.localFollowUps = []
    const list = vi.spyOn(h.runStore, 'list')
    h.bridge.restoreQueuedRuns(h.backend)
    expect(h.backend.localFollowUps.map(item => item.runId)).toEqual([queued.id])
    expect(list).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('uses dispatch evidence per run for recovery without searching history for identical prompts', async () => {
    const h = await harness()
    h.backend.sessionPath = join(h.backend.cwd, 'session.jsonl')
    const unsent = h.addQueued('repeat')
    const sent = h.addQueued('repeat')
    h.runStore.update(sent.id, run => { run.dispatchedAt = run.createdAt })
    const openSessionManager = vi.fn(() => ({ getEntries: () => [{ type: 'message', timestamp: new Date().toISOString(),
      message: { role: 'user', content: 'repeat' } }] }))
    Object.assign(h.bridge, { openSessionManager })
    h.backend.pendingRunIds = []
    h.backend.localFollowUps = []
    const candidates = await h.bridge.getRunRecoveryCandidates()
    expect(candidates.map(({ run }) => run.id)).toEqual([sent.id])
    expect(h.runStore.get(sent.id)?.state).toBe('interrupted')
    expect(h.runStore.get(unsent.id)?.state).toBe('queued')
    h.bridge.restoreQueuedRuns(h.backend)
    expect(h.backend.localFollowUps.map(item => item.runId)).toEqual([unsent.id])
    expect(openSessionManager).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('leaves persisted queue errors retired when restoring unsent runs', async () => {
    const h = await harness()
    const run = h.addQueued('unsent')
    h.runStore.update(run.id, current => { current.error = 'old process diagnostic' })
    h.backend.localFollowUps = []
    h.bridge.restoreQueuedRuns(h.backend)
    expect(h.bridge.projectedQueueSnapshot(h.backend)).toMatchObject({ followUpRunIds: [run.id], admissionErrors: [] })
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.flush()
  })
})

describe('AgentBridge immediate Tab enqueue', () => {
  const images: ImageContent[] = [
    { type: 'image', data: 'first-original', mimeType: 'image/png' },
    { type: 'image', data: 'second-original', mimeType: 'image/jpeg' }
  ]

  it.each([
    'busy', 'compacting', 'localQueueDispatching', 'localQueueDispatchPromise',
    'promptDispatch', 'runCompletionPromise', 'localFollowUps'
  ] as const)('takes an editable image draft immediately with %s occupied and no SDK receipt', async guard => {
    const h = await harness()
    // Enqueue/edit is isolated from the automatic pump in this fixture.
    h.backend.queueAutoReady = false
    const never = new Promise<void>(() => undefined)
    if (guard === 'localFollowUps') h.addQueued('older')
    else if (guard === 'promptDispatch') h.backend.promptDispatch = { promise: never, runId: 'current' }
    else if (guard === 'runCompletionPromise' || guard === 'localQueueDispatchPromise') h.backend[guard] = never
    else h.backend[guard] = true
    const ready = h.backend.queueAutoReady
    const beforeIds = h.backend.localFollowUps!.map(item => item.runId)
    h.getState.mockReturnValue(new Promise(() => undefined))
    const internals = h.bridge as unknown as {
      reserveDispatch(backend: BackendRecord): unknown
      syncBackendSession(backend: BackendRecord): Promise<void>
    }
    const reserve = vi.spyOn(internals, 'reserveDispatch')
    const sync = vi.spyOn(internals, 'syncBackendSession').mockReturnValue(never)
    let closed = false
    const queued = h.bridge.queue('draft with images', images).then(() => { closed = true })
    await dispatchGap()
    expect(closed).toBe(true)
    await queued
    expect(h.getState).not.toHaveBeenCalled()
    expect(reserve).not.toHaveBeenCalled()
    expect(sync).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    const item = h.backend.localFollowUps!.at(-1)!
    expect(h.backend.localFollowUps!.map(current => current.runId)).toEqual([...beforeIds, item.runId])
    expect(h.runStore.get(item.runId)).toMatchObject({
      id: item.runId, state: 'queued', prompt: { message: 'draft with images', images }
    })
    expect(h.runStore.get(item.runId)?.dispatchedAt).toBeUndefined()
    expect(h.runStore.get(item.runId)?.prompt.images).not.toBe(images)
    const payload = h.bridge.editQueuedMessage({ runId: item.runId, cwd: h.backend.cwd }, 7)
    expect(payload).toEqual({ runId: item.runId, text: 'draft with images', images })
    expect(payload.images).not.toBe(images)
    expect(payload.images[0]).not.toBe(images[0])
    expect(h.backend.localFollowUps!.map(current => current.runId)).toEqual(beforeIds)
    expect(h.backend.queueAutoReady).toBe(ready)
    expect(h.getState).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it.each(['agent_start', 'compaction_start', 'normal settle'] as const)(
    'appends an idle state-read draft after %s changes generation without stealing execution', async boundary => {
      const h = await harness()
      const internals = h.bridge as unknown as { reserveDispatch(backend: BackendRecord): unknown }
      const reserve = vi.spyOn(internals, 'reserveDispatch')
      const receipt = deferred<typeof h.state>()
      h.getState.mockReturnValueOnce(receipt.promise)
      const queued = h.bridge.queue('pending read draft', images)
      await dispatchGap()
      expect(h.getState).toHaveBeenCalledTimes(1)
      expect(reserve).not.toHaveBeenCalled()
      if (boundary === 'normal settle') {
        // A real root run can finish while a previously idle state receipt is pending.
        // Its actual checkpoint receipt still holds completion, preventing an automatic pump.
        Object.assign(h.bridge, { refreshRunCheckpoint: vi.fn(() => new Promise<void>(() => undefined)) })
        const run = h.bridge.createRun(h.backend, null, 'independent root', [], 'follow-up', 'queued')
        h.runStore.update(run.id, current => { current.state = 'running' })
        h.backend.activeRunId = run.id
        h.emit('agent_start')
        h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
        h.emit('agent_settled')
        await dispatchGap()
        // The captured SDK receipt still reports streaming; it must enqueue, not execute.
        receipt.resolve({ ...h.state, isStreaming: true })
      } else {
        h.emit(boundary)
        receipt.resolve({ ...h.state })
      }
      await queued
      const item = h.backend.localFollowUps!.at(-1)!
      expect(h.backend.localFollowUps).toEqual([{ runId: item.runId, text: 'pending read draft', images }])
      expect(h.runStore.get(item.runId)).toMatchObject({ state: 'queued', prompt: { message: 'pending read draft', images } })
      expect(h.runStore.get(item.runId)?.dispatchedAt).toBeUndefined()
      expect(reserve).not.toHaveBeenCalled()
      expect(h.prompt).not.toHaveBeenCalled()
      expect(h.steer).not.toHaveBeenCalled()
      await h.runStore.flush()
    }
  )

  it.each(['owner', 'client'] as const)('rejects an idle state receipt after %s replacement without adding the draft', async replacement => {
    const h = await harness()
    const receipt = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(receipt.promise)
    const queued = h.bridge.queue('stale owner draft', images)
    const rejected = expect(queued).rejects.toThrow('Agent 会话已关闭')
    await dispatchGap()
    if (replacement === 'owner') h.pool.set(h.backend.key, { ...h.backend })
    else h.backend.client = { ...h.backend.client } as BackendRecord['client']
    receipt.resolve({ ...h.state })
    await rejected
    expect(h.runs()).toEqual([])
    expect(h.backend.localFollowUps).toEqual([])
    expect(h.pool.get(h.backend.key)?.localFollowUps).toEqual([])
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
  })

  it('appends image Tabs when no real settle is known without clearing older items', async () => {
    const h = await harness()
    const older = h.addQueued('older')
    h.backend.queueAutoReady = false
    h.getState.mockReturnValue(new Promise(() => undefined))
    await h.bridge.queue('new draft', images)
    const newer = h.backend.localFollowUps![1]
    expect(h.backend.queueAutoReady).toBe(false)
    expect(h.backend.localFollowUps).toEqual([
      { runId: older.id, text: 'older', images: [] }, { runId: newer.runId, text: 'new draft', images }
    ])
    expect(h.runStore.get(older.id)?.state).toBe('queued')
    expect(h.runStore.get(newer.runId)?.state).toBe('queued')
    expect(h.getState).not.toHaveBeenCalled()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('keeps two busy image Tabs FIFO until every normal stop, settle and actual RPC receipt closes', async () => {
    const h = await harness()
    const originalReceipt = deferred<Disposition>()
    const firstReceipt = deferred<Disposition>()
    const secondReceipt = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => originalReceipt.promise)
      .mockImplementationOnce(() => firstReceipt.promise)
      .mockImplementationOnce(() => secondReceipt.promise)
    const original = h.bridge.send('original')
    await dispatchGap()
    await h.bridge.queue('same', images)
    const first = h.backend.localFollowUps![0]
    const reversed = [...images].reverse()
    await h.bridge.queue('same', reversed)
    const second = h.backend.localFollowUps![1]
    expect(first.runId).not.toBe(second.runId)
    expect(h.backend.localFollowUps).toEqual([
      { runId: first.runId, text: 'same', images }, { runId: second.runId, text: 'same', images: reversed }
    ])
    expect(h.prompt).toHaveBeenCalledTimes(1)
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    originalReceipt.resolve('started')
    await original
    await dispatchGap()
    expect(h.prompt.mock.calls[1]).toEqual(['same', images])
    expect(h.backend.activeRunId).toBe(first.runId)
    expect(h.backend.localFollowUps!.map(item => item.runId)).toEqual([second.runId])
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(2)
    const firstDispatch = h.backend.localQueueDispatchPromise!
    firstReceipt.resolve('started')
    await firstDispatch
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(3)
    expect(h.prompt.mock.calls[2]).toEqual(['same', reversed])
    expect(h.backend.activeRunId).toBe(second.runId)
    expect(h.backend.localFollowUps).toEqual([])
    const secondDispatch = h.backend.localQueueDispatchPromise!
    secondReceipt.resolve('started')
    await secondDispatch
    expect(h.runStore.get(first.runId)?.prompt.images).toEqual(images)
    expect(h.runStore.get(second.runId)?.prompt.images).toEqual(reversed)
    await h.runStore.flush()
  })

  it('does not let Tab steal an automatic dispatcher lease while real mode application awaits its RPC', async () => {
    const h = await harness()
    const first = h.addQueued('already shifted')
    h.backend.modePrimed = 'plan'
    const modeReceipt = deferred<Disposition>()
    const promptReceipt = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => modeReceipt.promise).mockImplementationOnce(() => promptReceipt.promise)
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await dispatchGap()
    const dispatch = h.backend.localQueueDispatchPromise!
    expect(h.prompt.mock.calls).toEqual([['/plan exit']])
    expect(h.backend.localFollowUps).toEqual([])
    expect(h.runStore.get(first.id)?.state).toBe('queued')
    await h.bridge.queue('new image Tab', images)
    const second = h.backend.localFollowUps![0]
    expect(h.backend.localQueueDispatchPromise).toBe(dispatch)
    expect(h.getState).toHaveBeenCalledTimes(1)
    expect(h.backend.localFollowUps).toEqual([{ runId: second.runId, text: 'new image Tab', images }])
    modeReceipt.resolve('started')
    await dispatchGap()
    expect(h.prompt.mock.calls).toEqual([['/plan exit'], ['already shifted', []]])
    expect(h.backend.activeRunId).toBe(first.id)
    expect(h.runStore.get(first.id)?.dispatchedAt).toEqual(expect.any(Number))
    expect(h.backend.localFollowUps!.map(item => item.runId)).toEqual([second.runId])
    promptReceipt.resolve('started')
    await dispatch
    expect(h.prompt).toHaveBeenCalledTimes(2)
    expect(h.runStore.get(second.runId)).toMatchObject({ state: 'queued', prompt: { message: 'new image Tab', images } })
    await h.runStore.flush()
  })
})

describe('AgentBridge latest history window', () => {
  // Wire-shaped fixtures enter at the SDK manager boundary; all parent links
  // are explicit, so getEntriesPage still traverses the real selected branch.
  async function history(records: Array<Partial<WireEntry>>, abandoned: WireEntry[] = []) {
    const h = await harness()
    const entries: WireEntry[] = records.map((record, index) => ({
      type: 'custom', id: `entry-${index}`, parentId: index ? `entry-${index - 1}` : null,
      timestamp: '2026-01-01T00:00:00.000Z', ...record
    }))
    const leafId = entries.at(-1)?.id ?? null
    const path = join(h.backend.cwd, 'history.jsonl')
    const open = vi.fn(async () => ({
      getSessionFile: () => path,
      getEntries: () => [...entries, ...abandoned] as unknown as SessionEntry[],
      getBranch: () => [...entries] as unknown as SessionEntry[],
      getEntryCount: () => entries.length + abandoned.length,
      getLeafId: () => leafId
    }))
    Object.assign(h.bridge, { openCurrentSessionManager: open })
    return { entries, leafId, page: (before?: number, limit?: number) => h.bridge.getEntriesPage(before, limit, path),
      index: () => h.bridge.getHistoryIndex(path) }
  }

  it.each([
    [5000, 5000], ['5000', 5000], ['2026-01-01T00:00:00.000Z', Date.parse('2026-01-01T00:00:00.000Z')],
    [undefined, undefined], ['', undefined], [0, undefined], [NaN, undefined], [Infinity, undefined], ['invalid', undefined]
  ])('indexes the actual message clock independently of entry append time (%j)', async (clock, expected) => {
    const h = await history([{ type: 'message', timestamp: '2030-01-01T00:00:00.000Z',
      message: { role: 'user', content: 'synthetic', timestamp: clock } }])
    const index = await h.index()
    expect(index?.landmarks).toHaveLength(1)
    expect(index?.landmarks[0]).toMatchObject({ entryId: 'entry-0', ordinal: 1,
      timestamp: '2030-01-01T00:00:00.000Z' })
    expect(index?.landmarks[0].messageTimestamp).toBe(expected)
    expect(h.entries[0].message?.timestamp).toBe(clock)
  })

  const metadataTail = () => Array.from({ length: 300 }, (_, index): Partial<WireEntry> =>
    index % 2 ? { customType: 'usage', data: { tokens: index } } : {
      type: 'message', message: { role: 'toolResult', toolCallId: 'call', toolName: 'read',
        content: [{ type: 'text', text: 'result' }], isError: false, timestamp: index }
    })

  it('keeps bounded content and physical cursors while folding the full selected branch tail', async () => {
    const records: Array<Partial<WireEntry>> = [
      ...Array.from({ length: 270 }, (): Partial<WireEntry> => ({
        type: 'message', message: { role: 'user', content: 'older', timestamp: 1 }
      })),
      { type: 'message', message: { role: 'assistant', content: [
        { type: 'toolCall', id: 'call', name: 'read', arguments: { path: 'a.ts' } }
      ], timestamp: 2 } },
      ...metadataTail(),
      { customType: 'plan-mode-state', data: { enabled: true } },
      { customType: 'pion-task-state', data: { native: 'pion', tasks: [
        { id: 1, subject: 'selected task', status: 'pending' }
      ], nextId: 2 } }
    ]
    const h = await history(records, [{
      type: 'message', id: 'abandoned', parentId: 'entry-0', timestamp: 'date',
      message: { role: 'assistant', content: 'not selected' }
    }])
    const page = await h.page()
    expect(page).toMatchObject({ start: 111, end: records.length, total: records.length,
      leafId: h.leafId, mode: 'plan', taskSnapshot: [{ id: 1, title: 'selected task', status: 'pending' }] })
    expect(page?.entries).toEqual(h.entries.slice(111, 271))
    expect(page?.toolResults).toHaveLength(150)
    expect(page?.toolResults.every((entry) => entry.message?.toolCallId === 'call')).toBe(true)
    const capped = await h.page(undefined, 999)
    expect(capped?.entries).toHaveLength(240)
    expect(capped?.start).toBe(31)
    expect(capped?.end).toBe(records.length)
  })

  it.each<WireMessage>([
    { role: 'user', content: [{ type: 'image', data: 'AA==', mimeType: 'image/png' }] },
    { role: 'assistant', content: [{ type: 'text', text: 'answer' }] },
    { role: 'assistant', content: [{ type: 'thinking', thinking: 'reasoning' }] },
    { role: 'assistant', content: [], stopReason: 'error' },
    { role: 'assistant', content: [], errorMessage: 'provider failed' }
  ])('retains the last displayable message before empty assistants and metadata (%j)', async (message) => {
    const h = await history([
      { type: 'message', message },
      { type: 'message', message: { role: 'assistant', content: [] } },
      { type: 'message', message: { role: 'assistant', content: [{ type: 'toolCall',
        id: 'child', name: 'read', arguments: {}, parentToolCallId: 'parent' }] } },
      ...metadataTail()
    ])
    expect(await h.page()).toMatchObject({ entries: [h.entries[0]], start: 0, end: 303, total: 303 })
  })

  it('retains compaction summaries, including an empty summary string', async () => {
    const h = await history([{ type: 'compaction', summary: '' }, ...metadataTail()])
    expect(await h.page()).toMatchObject({ entries: [h.entries[0]], start: 0, end: 301 })
  })

  it('returns successful empty windows for entirely non-displayable and genuinely empty branches', async () => {
    for (const records of [[], metadataTail(), [
      { type: 'custom_message', customType: 'notice', content: 'not a transcript row', display: true },
      { type: 'model_change', provider: 'openai', modelId: 'model' },
      { type: 'message', message: { role: 'assistant', content: [], stopReason: 'aborted', errorMessage: 'Request aborted' } },
      { type: 'message', message: { role: 'assistant', content: [], stopReason: 'stop', errorMessage: 'stale failure' } }
    ]] as Array<Array<Partial<WireEntry>>>) {
      const h = await history(records)
      expect(await h.page()).toMatchObject({ entries: [], toolResults: [], start: 0,
        end: records.length, total: records.length, leafId: h.leafId })
    }
  })

  it('preserves explicit physical paging, including non-finite numeric cursors', async () => {
    const h = await history([{ type: 'message', message: { role: 'user', content: 'question' } }, ...metadataTail()])
    for (const before of [0, 20, 301, 999, Infinity, NaN]) {
      const end = Number.isFinite(before) ? Math.min(Math.max(Math.trunc(before), 0), 301) : 301
      const start = Math.max(0, end - 160)
      expect(await h.page(before)).toMatchObject({ entries: h.entries.slice(start, end), start, end, total: 301 })
    }
  })
})

describe('AgentBridge live session state', () => {
  it('forwards native inactive owned delta/identity/settled once with its actual scope and no selection or global refresh', async () => {
    const h = await harness()
    await h.bridge.send('owned A')
    h.emit('agent_start')
    h.backend.sessionPath = join(h.backend.cwd, 'actual-A.jsonl')
    Object.assign(h.bridge, { host: { nativeScopedEvents: true } })
    h.bridge.activeKey = 'backend-B'
    h.wireSend.mockClear()
    const pushSessionInfo = vi.fn(async () => undefined)
    const refreshSidebarSessions = vi.fn(async () => undefined)
    const setActiveBackendStatus = vi.fn()
    Object.assign(h.bridge, { pushSessionInfo, refreshSidebarSessions, setActiveBackendStatus })
    const message = { role: 'assistant', timestamp: 2, content: [] }
    h.emit('message_start', { message })
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'A delta' } })
    h.emit('message_end', { message: { ...message, stopReason: 'aborted' } })
    h.emit('agent_end', { messages: [{ ...message, stopReason: 'aborted' }] })
    h.emit('agent_settled')
    const events = h.wireSend.mock.calls.filter(call => call[0] === nativeEventChannel).map(call => call[1])
    expect(events.map(event => event.type)).toEqual(['message_start', 'message_update', 'message_end', 'agent_end', 'agent_settled'])
    const scope = h.backend.liveState!.metadata(h.backend.cwd, h.backend.sessionPath)
    for (const event of events) expect(event._pionLive).toMatchObject({ backendId: scope.backendId,
      cwd: h.backend.cwd, sessionPath: h.backend.sessionPath })
    expect(events.map(event => event._pionLive.revision)).toEqual([2, 3, 4, 5, 6])
    expect(events[0].message._pionLiveMessageId).toBe(`${scope.backendId}:1`)
    expect(events[2].message._pionLiveMessageId).toBe(events[0].message._pionLiveMessageId)
    expect(events[1].assistantMessageEvent.delta).toBe('A delta')
    expect(h.runs()[0].state).toBe('aborted')
    expect(h.bridge.activeKey).toBe('backend-B')
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.ensureActiveBackend).toHaveBeenCalledTimes(1)
    expect(pushSessionInfo).not.toHaveBeenCalled()
    expect(refreshSidebarSessions).not.toHaveBeenCalled()
    expect(setActiveBackendStatus).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it.each([undefined, false])('keeps default/Electron inactive streams private with opt-in %s', async nativeScopedEvents => {
    const h = await harness()
    if (nativeScopedEvents !== undefined) Object.assign(h.bridge, { host: { nativeScopedEvents } })
    h.bridge.activeKey = 'backend-B'
    h.emit('message_start', { message: { role: 'assistant', content: [] } })
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'private A' } })
    h.emit('agent_settled')
    expect(h.wireSend.mock.calls.filter(call => call[0] === nativeEventChannel)).toEqual([])
    expect(h.backend.liveState!.snapshot(h.backend.cwd).events).toHaveLength(2)
  })

  it.each(['retired', 'replaced-client', 'replaced-backend', 'capability-epoch'])('rejects inactive native publication after %s', async retirement => {
    const h = await harness()
    Object.assign(h.bridge, { host: { nativeScopedEvents: true } })
    h.bridge.activeKey = 'backend-B'
    if (retirement === 'retired') Object.assign(h.bridge, { hostServicesClosing: true })
    if (retirement === 'replaced-client') h.backend.client = {} as BackendRecord['client']
    if (retirement === 'replaced-backend') h.pool.delete(h.backend.key)
    if (retirement === 'capability-epoch') {
      Object.assign(h.backend, { capability: { epoch: {} } })
      // A synchronous lifecycle callback may retire the scope during admission.
      Object.assign(h.bridge, { syncBackendSession: vi.fn(async () => { h.backend.capability!.epoch = {} }) })
    }
    h.emit('message_start', { message: { role: 'assistant', content: [] } })
    h.emit('agent_settled')
    expect(h.wireSend.mock.calls.filter(call => call[0] === nativeEventChannel)).toEqual([])
  })

  it('accepts subsequent events in the current capability epoch after a completed capability change', async () => {
    const h = await harness()
    Object.assign(h.bridge, { host: { nativeScopedEvents: true } })
    h.bridge.activeKey = 'backend-B'
    Object.assign(h.backend, { capability: { epoch: {} } })
    h.emit('message_start', { message: { role: 'assistant', content: [] } })
    h.backend.capability!.epoch = {}
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'new epoch' } })
    expect(h.wireSend.mock.calls.filter(call => call[0] === nativeEventChannel).map(call => call[1].type))
      .toEqual(['message_start', 'message_update'])
  })

  it('keeps native scoped publication behind private/nested consumers and avoids active duplicates', async () => {
    const h = await harness()
    Object.assign(h.bridge, { host: { nativeScopedEvents: true } })
    h.bridge.activeKey = 'backend-B'
    h.emit('extension_ui_request', { widgetKey: SUBAGENT_SESSION_WIDGET_KEY, method: 'setWidget', widgetLines: ['private'] })
    h.emit('message_start', { parentToolCallId: 'child', message: { role: 'assistant', content: 'nested' } })
    expect(h.wireSend.mock.calls.filter(call => call[0] === nativeEventChannel)).toEqual([])
    h.bridge.activeKey = h.backend.key
    h.emit('message_start', { message: { role: 'assistant', content: [] } })
    expect(h.wireSend.mock.calls.filter(call => call[0] === nativeEventChannel)).toHaveLength(1)
  })

  it('forwards stable root identities shared by the snapshot without resending the prompt or mutating SDK messages', async () => {
    const h = await harness()
    await h.bridge.send('one question')
    const message = { role: 'user', timestamp: 1, content: 'one question' }
    h.emit('agent_start')
    h.emit('message_start', { message, preserved: 'root-field' })
    h.emit('message_end', { message })
    const forwarded = h.wireSend.mock.calls.map((call) => call[1]).filter((event) =>
      event.type === 'message_start' || event.type === 'message_end')
    const id = `${h.backend.liveState!.backendId}:1`
    expect(forwarded).toHaveLength(2)
    expect(forwarded[0]).toMatchObject({ preserved: 'root-field', message: { _pionLiveMessageId: id } })
    expect(forwarded[1]).toMatchObject({ message: { _pionLiveMessageId: id } })
    expect(h.backend.liveState!.snapshot(h.backend.cwd).events.every((event) => messageOf(event)._pionLiveMessageId === id)).toBe(true)
    const entry = { type: 'message', id: 'disk-user', parentId: 'actual-parent', timestamp: 'date', message }
    h.emit('entry_appended', { entry, preserved: 'entry-field' })
    const forwardedEntry = h.wireSend.mock.calls.map((call) => call[1]).find((event) => event.type === 'entry_appended')
    expect(forwardedEntry).toMatchObject({ preserved: 'entry-field', entry: { parentId: 'actual-parent', message: {
      _pionLiveMessageId: id, _pionLiveEntryId: 'disk-user'
    } } })
    expect(entry.message).not.toHaveProperty('_pionLiveEntryId')
    expect(message).not.toHaveProperty('_pionLiveMessageId')
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.steer).not.toHaveBeenCalled()
  })

  it('projects inactive roots with the same identity later forwarded, while nested messages stay excluded', async () => {
    const h = await harness()
    h.bridge.activeKey = 'elsewhere'
    h.emit('message_start', { message: { role: 'user', timestamp: 1, content: 'background' } })
    h.emit('message_start', { parentToolCallId: 'child', message: { role: 'user', timestamp: 1, content: 'nested' } })
    expect(h.backend.liveState!.snapshot(h.backend.cwd).events).toHaveLength(1)
    const id = `${h.backend.liveState!.backendId}:1`
    h.bridge.activeKey = h.backend.key
    h.emit('message_end', { message: { role: 'user', timestamp: 1, content: 'background' } })
    const forwarded = h.wireSend.mock.calls.map((call) => call[1]).find((event) => event.type === 'message_end')
    expect(forwarded).toMatchObject({ message: { _pionLiveMessageId: id } })
    expect(JSON.stringify(h.backend.liveState!.snapshot(h.backend.cwd))).not.toContain('nested')
    expect(h.prompt).not.toHaveBeenCalled()
  })

  it('bounds UI waiting to two seconds, shares the real pending RPC, and overlays latest live flags', async () => {
    const h = await harness()
    await h.bridge.getSessionInfo() // last successful SDK state
    const pending = deferred<typeof h.state>()
    h.getState.mockReturnValue(pending.promise)
    vi.useFakeTimers()
    const first = h.bridge.getSessionInfo()
    const second = h.bridge.getSessionInfo()
    h.emit('agent_start')
    h.emit('compaction_start', { reason: 'manual' })
    h.emit('message_start', { message: { role: 'assistant', timestamp: 1, content: [] } })
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'latest' } })
    await vi.advanceTimersByTimeAsync(2_000)
    const [a, b] = await Promise.all([first, second])
    expect(a).toMatchObject({ sessionId: 'session-1', messageCount: 1, isStreaming: true, isCompacting: true })
    expect(JSON.stringify(b?.liveState?.events)).toContain('latest')
    expect(h.getState).toHaveBeenCalledTimes(2)
    const retry = h.bridge.getSessionInfo()
    await vi.advanceTimersByTimeAsync(2_000)
    await retry
    expect(h.getState).toHaveBeenCalledTimes(2) // timeout is not RPC cancellation
    expect(h.backend.modePrimed).toBe('build')
  })

  it('warms a late successful snapshot without emitting STATE or mixing a new selection', async () => {
    const h = await harness()
    const pending = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(pending.promise)
    vi.useFakeTimers()
    const loading = h.bridge.getSessionInfo()
    await vi.advanceTimersByTimeAsync(2_000)
    expect(await loading).toBeNull() // fresh path/id unknown; no fabricated identity
    h.bridge.activeKey = 'other-project'
    h.bridge.sessionSelectionGeneration++
    pending.resolve({ ...h.state, messageCount: 9 })
    await dispatchGap()
    expect(h.wireSend).not.toHaveBeenCalled()
    h.bridge.activeKey = h.backend.key
    h.bridge.sessionSelectionGeneration++
    h.getState.mockReturnValue(new Promise(() => undefined))
    h.backend.busy = true
    const restored = h.bridge.getSessionInfo()
    await vi.advanceTimersByTimeAsync(2_000)
    expect(await restored).toMatchObject({ sessionId: 'session-1', messageCount: 9, isStreaming: true })
  })

  it('describes persisted history when a hot RPC hangs without inventing counts or model', async () => {
    const h = await harness()
    h.backend.sessionPath = join(h.backend.cwd, 'persisted.jsonl')
    h.backend.busy = true
    h.getState.mockReturnValue(new Promise(() => undefined))
    const currentManager = vi.fn(async () => ({
      buildSessionContext: () => ({ messages: [{ role: 'user' }, { role: 'assistant' }], thinkingLevel: 'off' }),
      getSessionFile: () => h.backend.sessionPath, getSessionId: () => 'persisted-id', getSessionName: () => 'saved'
    }))
    Object.assign(h.bridge, { openCurrentSessionManager: currentManager })
    vi.useFakeTimers()
    const loading = h.bridge.getSessionInfo()
    await vi.advanceTimersByTimeAsync(2_000)
    expect(await loading).toMatchObject({ sessionId: 'persisted-id', messageCount: 2, isStreaming: true })
    expect(currentManager).toHaveBeenCalledWith(h.backend.sessionPath)
    expect(h.backend.modePrimed).toBe('build')
  })

  it.each([false, true])('does not wait for SDK initialization or fake state for a cold session (persisted=%s)', async (persisted) => {
    const h = await harness()
    h.backend.phase = 'starting'
    h.backend.startPromise = new Promise(() => undefined)
    h.backend.busy = true
    const path = join(h.backend.cwd, 'cold.jsonl')
    const currentManager = vi.fn(async () => ({
      buildSessionContext: () => ({ messages: [], thinkingLevel: 'off' }),
      getSessionFile: () => path, getSessionId: () => 'cold-id', getSessionName: () => undefined
    }))
    Object.assign(h.bridge, { activeSessionPath: persisted ? path : null, openCurrentSessionManager: currentManager })
    if (persisted) expect(await h.bridge.getSessionInfo()).toMatchObject({ sessionId: 'cold-id', messageCount: 0, isStreaming: true })
    else expect(await h.bridge.getSessionInfo()).toBeNull()
    expect(h.backend.busy).toBe(true)
    expect(h.getState).not.toHaveBeenCalled()
    expect(currentManager).toHaveBeenCalledTimes(persisted ? 1 : 0)
  })

  it('rejects a timed-out old-project result instead of applying its cache to the new selection', async () => {
    const h = await harness()
    await h.bridge.getSessionInfo()
    h.getState.mockReturnValue(new Promise(() => undefined))
    vi.useFakeTimers()
    const loading = h.bridge.getSessionInfo()
    h.bridge.activeKey = 'new-project'
    h.bridge.sessionSelectionGeneration++
    await vi.advanceTimersByTimeAsync(2_000)
    expect(await loading).toBeNull()
  })

  it('delivers a background session name and independent usage to their original worktree', async () => {
    const h = await harness()
    const sessionPath = join(h.backend.cwd, 'background.jsonl')
    h.backend.sessionPath = sessionPath
    const scheduleSession = vi.fn(), invalidate = vi.fn()
    Object.assign(h.bridge, { host: { nativeScopedEvents: true }, activeKey: 'backend-B',
      activeCwd: join(h.backend.cwd, 'other'), usageLedger: { scheduleSession }, sessionListCache: { invalidate } })
    h.emit('entry_appended', { entry: { type: 'usage', kind: 'session_title' } })
    h.emit('session_info_changed', { name: '侧栏会话归档' })
    expect(scheduleSession).toHaveBeenCalledExactlyOnceWith(sessionPath)
    expect(invalidate).toHaveBeenCalledExactlyOnceWith(h.backend.cwd)
    expect(h.wireSend).toHaveBeenLastCalledWith(nativeEventChannel, {
      type: 'session_info_changed', name: '侧栏会话归档', _pionLive: h.backend.liveState!.metadata(h.backend.cwd, sessionPath)
    })
    expect(h.bridge.activeKey).toBe('backend-B')
    expect(h.prompt).not.toHaveBeenCalled()
    await h.runStore.shutdown()
  })

  it('invalidates persisted sidebar summaries on message completion, not token or queue activity', async () => {
    const h = await harness()
    const invalidate = vi.fn()
    Object.assign(h.bridge, { sessionListCache: { invalidate } })
    h.emit('message_start', { message: { role: 'assistant', timestamp: 1, content: [] } })
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'stream' } })
    h.emit('queue_updated', { steering: [], followUp: [] })
    expect(invalidate).not.toHaveBeenCalled()
    h.emit('message_end', { message: { role: 'assistant', timestamp: 1, content: [{ type: 'text', text: 'done' }] } })
    expect(invalidate).toHaveBeenCalledExactlyOnceWith(h.backend.cwd, { soft: true })
    h.emit('session_info_changed', { name: 'renamed' })
    expect(invalidate).toHaveBeenLastCalledWith(h.backend.cwd)
    expect((h.bridge as unknown as { syncBackendSession: ReturnType<typeof vi.fn> }).syncBackendSession).toHaveBeenCalledWith(h.backend)
  })

  it('publishes a first persisted session on the next message after a softly dirtied empty scan', async () => {
    const h = await harness()
    const path = join(h.backend.cwd, 'first.jsonl')
    Object.assign(h.state, { sessionFile: path })
    const pending = deferred<import('../../../src/shared/types').SessionMeta[]>()
    const persisted = { path, id: 'session-1', timestamp: '', mtime: 1, preview: 'first', messageCount: 1 }
    const load = vi.fn().mockImplementationOnce(() => pending.promise).mockResolvedValue([persisted])
    const cache = new SessionListCache(load)
    const prototype = AgentBridge.prototype as unknown as { syncBackendSession(backend: BackendRecord): Promise<void> }
    Object.assign(h.bridge, {
      sessionListCache: cache,
      backendKeysBySessionPath: new Map(),
      updateRunSession: vi.fn(), restoreQueuedRuns: vi.fn(),
      listSessions: (cwd: string) => cache.list(cwd),
      syncBackendSession: prototype.syncBackendSession
    })
    h.emit('message_start', { message: { role: 'user', timestamp: 1, content: [] } })
    await dispatchGap()
    expect(load).toHaveBeenCalledTimes(1)
    h.emit('message_end', { message: { role: 'user', timestamp: 1, content: [] } })
    pending.resolve([])
    await dispatchGap()
    expect(load).toHaveBeenCalledTimes(1)
    expect(h.backend.sidebarPublishedSessionPath).toBeUndefined()
    h.emit('message_start', { message: { role: 'assistant', timestamp: 2, content: [] } })
    await dispatchGap()
    expect(load).toHaveBeenCalledTimes(2)
    expect(h.backend.sidebarPublishedSessionPath).toBe(path)
    expect(h.wireSend.mock.calls.some((call) => Array.isArray(call[1]) && call[1][0]?.path === path)).toBe(true)
  })

  it.each(['send', 'queue'] as const)('keeps an accepted %s when sidebar discovery fails, then publishes on a later message', async (method) => {
    const h = await harness()
    const path = join(h.backend.cwd, 'first.jsonl')
    Object.assign(h.state, { sessionFile: path })
    const old = { path: join(h.backend.cwd, 'old.jsonl'), id: 'old', timestamp: '', mtime: 1, preview: 'old', messageCount: 1 }
    const persisted = { ...old, path, id: 'session-1', preview: 'first' }
    const failure = new Error('SessionDiscoveryError: file changed during read')
    const load = vi.fn().mockResolvedValueOnce([old]).mockRejectedValueOnce(failure).mockResolvedValue([old, persisted])
    const cache = new SessionListCache(load)
    const previous = await cache.list(h.backend.cwd)
    cache.invalidate(h.backend.cwd)
    const prototype = AgentBridge.prototype as unknown as { syncBackendSession(backend: BackendRecord): Promise<void> }
    Object.assign(h.bridge, {
      sessionListCache: cache, backendKeysBySessionPath: new Map(),
      updateRunSession: vi.fn(), restoreQueuedRuns: vi.fn(),
      listSessions: (cwd: string) => cache.list(cwd), syncBackendSession: prototype.syncBackendSession
    })
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    try {
      await expect(h.bridge[method]('first')).resolves.toBeUndefined()
      expect(h.prompt).toHaveBeenCalledExactlyOnceWith('first', [])
      expect(h.runs()).toHaveLength(1)
      expect(h.runs()[0]).toMatchObject({ state: 'dispatching', dispatchedAt: expect.any(Number) })
      expect(h.backend.busy).toBe(true)
      expect(h.backend.queueAutoReady).toBe(false)
      expect(h.backend.sidebarPublishedSessionPath).toBeUndefined()
      expect(h.backend.localFollowUps).toEqual([])
      expect(warn).toHaveBeenCalledExactlyOnceWith('[oneiron] session publication failed:', failure)
      expect(h.wireSend.mock.calls.filter(call => Array.isArray(call[1]))).toEqual([])
      // The failed scan left its prior source intact, with no fabricated empty result.
      expect(previous).toEqual([old])
      expect((cache as unknown as { entries: Map<string, { value: unknown }> }).entries.get(h.backend.cwd)?.value).toEqual([old])
      expect(load).toHaveBeenCalledTimes(2) // failure did not start a retry loop
      h.emit('message_end', { message: { role: 'user', timestamp: 1, content: [] } })
      await dispatchGap()
      expect(load).toHaveBeenCalledTimes(3)
      expect(h.backend.sidebarPublishedSessionPath).toBe(path)
      expect(h.wireSend.mock.calls.some(call => Array.isArray(call[1]) && call[1].some(row => row.path === path))).toBe(true)
      expect(h.prompt).toHaveBeenCalledTimes(1)
    } finally {
      warn.mockRestore()
      await h.runStore.flush()
    }
  })

  it.each(['send', 'queue'] as const)('still rejects an actual %s prompt RPC failure and holds its unknown dispatch', async (method) => {
    const h = await harness()
    const failure = new Error('prompt transport closed after invocation')
    h.prompt.mockRejectedValueOnce(failure)
    const listSessions = vi.fn().mockRejectedValue(new Error('sidebar unavailable'))
    const prototype = AgentBridge.prototype as unknown as { syncBackendSession(backend: BackendRecord): Promise<void> }
    Object.assign(h.bridge, { listSessions, syncBackendSession: prototype.syncBackendSession })
    await expect(h.bridge[method]('first')).rejects.toBe(failure)
    expect(h.prompt).toHaveBeenCalledExactlyOnceWith('first', [])
    expect(h.runs()).toHaveLength(1)
    expect(h.runs()[0]).toMatchObject({ state: 'interrupted', dispatchedAt: expect.any(Number) })
    expect(h.backend.busy).toBe(true)
    expect(h.backend.queueAutoReady).toBe(false)
    expect(h.backend.localFollowUps).toEqual([])
    expect(listSessions).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('records background output without forwarding ordinary events and returns a complete selected snapshot', async () => {
    const h = await harness()
    h.bridge.activeKey = 'other'
    h.emit('message_start', { message: { role: 'assistant', timestamp: 1, content: [] } })
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'background' } })
    expect(h.wireSend).not.toHaveBeenCalled()
    h.bridge.activeKey = h.backend.key
    const info = await h.bridge.getSessionInfo()
    expect(JSON.stringify(info?.liveState?.events)).toContain('background')
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'active' } })
    expect(h.wireSend.mock.calls.at(-1)?.[1]).toMatchObject({
      _pionLive: { backendId: info?.liveState?.backendId, revision: 3, cwd: h.backend.cwd }
    })
  })

  it('captures events that arrive during getState rather than a pre-await snapshot', async () => {
    const h = await harness()
    const pending = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(pending.promise)
    const info = h.bridge.getSessionInfo()
    h.emit('message_start', { message: { role: 'assistant', timestamp: 1 } })
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'during await' } })
    pending.resolve(h.state)
    expect(JSON.stringify((await info)?.liveState?.events)).toContain('during await')
  })

  it('pairs a post-await agent_start snapshot with authoritative busy flags, not stale idle RPC flags', async () => {
    const h = await harness()
    const pending = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(pending.promise)
    const info = h.bridge.getSessionInfo()
    h.emit('agent_start')
    h.emit('message_start', { message: { role: 'assistant', timestamp: 1 } })
    h.emit('message_update', { assistantMessageEvent: { type: 'text_delta', delta: 'new run' } })
    pending.resolve({ ...h.state, isStreaming: false, isCompacting: false })
    const result = await info
    expect(result).toMatchObject({ isStreaming: true, isCompacting: false, liveState: { revision: 3 } })
    expect(JSON.stringify(result?.liveState?.events)).toContain('new run')
  })

  it('does not restore streaming from an older RPC after the event lifecycle settles', async () => {
    const h = await harness()
    h.emit('agent_start')
    const pending = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(pending.promise)
    const info = h.bridge.getSessionInfo()
    h.emit('agent_settled')
    pending.resolve({ ...h.state, isStreaming: true, isCompacting: true })
    expect(await info).toMatchObject({ isStreaming: false, isCompacting: false, liveState: { revision: 2 } })
  })

  it('keeps an in-flight compaction busy across a stale state reply', async () => {
    const h = await harness()
    const pending = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(pending.promise)
    const info = h.bridge.getSessionInfo()
    h.emit('compaction_start', { reason: 'manual' })
    pending.resolve({ ...h.state, isStreaming: false, isCompacting: false })
    expect(await info).toMatchObject({ isStreaming: true, isCompacting: true })
  })

  it('does not hide a dispatch reservation before the first agent_start event', async () => {
    const h = await harness()
    h.backend.busy = true
    expect(await h.bridge.getSessionInfo()).toMatchObject({ isStreaming: true, isCompacting: false })
  })

  it.each(['replacement', 'selection', 'history'] as const)('rejects a late getState after %s changes', async (change) => {
    const h = await harness()
    const pending = deferred<typeof h.state>()
    h.getState.mockReturnValueOnce(pending.promise)
    const info = h.bridge.getSessionInfo()
    if (change === 'replacement') h.pool.set(h.backend.key, { ...h.backend })
    if (change === 'selection') h.bridge.sessionSelectionGeneration += 2 // A -> B -> A
    if (change === 'history') h.bridge.historyRevision++
    pending.resolve(h.state)
    expect(await info).toBeNull()
  })
})

describe('AgentBridge send and local queue', () => {
  async function interactionHarness() {
    const h = await harness()
    const writes = vi.fn()
    Object.assign(h.backend.client, { process: { stdin: { writable: true, write: writes } } })
    Object.assign(h.bridge, {
      pendingRequests: new PendingRequestStore({
        pushToolPermissionRequests: () => undefined, pushExtensionUiRequests: () => undefined
      }),
      pushToolPermissionRequests: vi.fn(), pushExtensionUiRequests: vi.fn(),
      notifyToolPermissionRequested: vi.fn()
    })
    const bridge = h.bridge as unknown as AgentBridge
    const handle = (event: unknown) => (bridge as unknown as {
      handleExtensionUiRequest(backend: BackendRecord, event: unknown): boolean
    }).handleExtensionUiRequest(h.backend, event)
    const ask = (timeout = 60_000, method: 'input' | 'confirm' = 'input') => {
      handle({ type: 'extension_ui_request', id: 'ask', method, title: 'Question',
        ...(method === 'confirm' ? { message: 'Proceed?' } : {}), timeout })
      return bridge.getPendingExtensionUiRequests()[0].id
    }
    const permission = (timeout = 60_000) => {
      handle({ type: 'extension_ui_request', id: 'permission', method: 'select', timeout,
        title: `${TOOL_PERMISSION_MARKER}${JSON.stringify({ cwd: h.backend.cwd, toolName: 'write',
          category: 'write', policyCategories: ['write'], summary: 'write file', detail: 'file',
          risks: [], canRemember: false })}` })
      return bridge.getPendingToolPermissionRequests()[0].id
    }
    return { ...h, interactionBridge: bridge, writes, ask, permission }
  }

  it.each(['cancel', 'blank', 'negative', 'deny'] as const)(
    'does not latch on %s and auto-dispatches only after normal settle and checkpoint cleanup', async (response) => {
      const h = await interactionHarness()
      const completion = deferred<void>()
      Object.assign(h.bridge, { refreshRunCheckpoint: vi.fn(() => completion.promise) })
      await h.bridge.send('first')
      const firstId = h.backend.activeRunId!
      h.emit('agent_start')
      const queued = h.addQueued('later')
      if (response === 'deny') {
        await h.interactionBridge.resolveToolPermission(h.permission(), 'deny')
        expect(JSON.parse(h.writes.mock.calls[0][0])).toMatchObject({ id: 'permission', value: 'deny' })
      } else {
        await h.interactionBridge.resolveExtensionUiRequest(h.ask(60_000, response === 'negative' ? 'confirm' : 'input'),
          response === 'cancel' ? { cancelled: true } : response === 'blank' ? { value: '   ' } : { confirmed: false })
      }
      expect(h.backend.turnInterrupted).not.toBe(true)
      expect(h.backend.queueAutoReady).toBe(false)
      expect(h.prompt).toHaveBeenCalledTimes(1)
      h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
      await dispatchGap()
      expect(h.prompt).toHaveBeenCalledTimes(1)
      h.emit('agent_settled')
      await dispatchGap()
      expect(h.runStore.get(firstId)?.state).toBe('completed')
      expect(h.prompt).toHaveBeenCalledTimes(1)
      completion.resolve()
      await dispatchGap()
      expect(h.prompt).toHaveBeenNthCalledWith(2, 'later', [])
      expect(h.backend.activeRunId).toBe(queued.id)
      await h.runStore.flush()
    }
  )

  it.each(['tool-error', 'deny-tool-error', 'question-timeout', 'permission-timeout'] as const)(
    'advances one FIFO item after %s actually settles, not at the error or agent_end', async (failure) => {
      const h = await interactionHarness()
      vi.useFakeTimers()
      await h.bridge.send('first')
      const firstId = h.backend.activeRunId!
      h.emit('agent_start')
      if (failure === 'tool-error' || failure === 'deny-tool-error') {
        h.emit('tool_execution_start', { toolCallId: 'write-call', toolName: 'write' })
        if (failure === 'deny-tool-error') {
          await h.interactionBridge.resolveToolPermission(h.permission(), 'deny')
          expect(h.backend.turnInterrupted).not.toBe(true)
        }
        h.emit('tool_execution_end', { toolCallId: 'write-call', toolName: 'write', isError: true })
      } else {
        if (failure === 'question-timeout') h.ask(1_000)
        else h.permission(1_000)
        await vi.advanceTimersByTimeAsync(1_250)
        expect(failure === 'question-timeout' ? h.interactionBridge.getPendingExtensionUiRequests()
          : h.interactionBridge.getPendingToolPermissionRequests()).toEqual([])
      }
      expect(h.backend.turnInterrupted).toBe(true)
      const queued = h.addQueued('later')
      const last = h.addQueued('last')
      h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
      await dispatchGap()
      expect(h.prompt).toHaveBeenCalledTimes(1)
      h.emit('agent_settled')
      await dispatchGap()
      expect(h.prompt).toHaveBeenNthCalledWith(2, 'later', [])
      expect(h.prompt).toHaveBeenCalledTimes(2)
      expect(h.runStore.get(firstId)?.state).toBe('interrupted')
      expect(h.backend.activeRunId).toBe(queued.id)
      expect(h.runStore.get(last.id)?.state).toBe('queued')
      await h.runStore.flush()
    }
  )

  it.each([
    ['cancel', 'unknown'], ['deny', 'unknown'], ['cancel', 'tool-error'], ['deny', 'tool-error'],
    ['cancel', 'timeout'], ['deny', 'timeout']
  ] as const)('ordinary %s after an ended %s turn does not suppress later FIFO settlement', async (response, failure) => {
    const h = await interactionHarness()
    vi.useFakeTimers()
    await h.bridge.send('first')
    h.emit('agent_start')
    if (failure === 'tool-error') {
      h.emit('tool_execution_start', { toolCallId: 'old-call', toolName: 'read' })
      h.emit('tool_execution_end', { toolCallId: 'old-call', toolName: 'read', isError: true })
    } else if (failure === 'timeout') {
      h.ask(1_000)
      await vi.advanceTimersByTimeAsync(1_000)
    }
    h.emit('agent_settled')
    await dispatchGap()
    await h.bridge.send('manual recovery')
    h.emit('agent_start')
    const queued = h.addQueued('later')
    if (response === 'cancel') await h.interactionBridge.resolveExtensionUiRequest(h.ask(), { cancelled: true })
    else await h.interactionBridge.resolveToolPermission(h.permission(), 'deny')
    expect(h.backend.turnInterrupted).toBe(false)
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(3)
    expect(h.runStore.get(queued.id)?.state).toBe('dispatching')
    await h.runStore.flush()
  })

  it.each([undefined, 'length', 'toolUse', 'unknown', 'aborted', 'error'])(
    'advances one queued item on actual settled regardless of terminal stop classification (%s)', async (stopReason) => {
      const h = await harness()
      await h.bridge.send('first')
      const firstId = h.backend.activeRunId!
      h.emit('agent_start')
      const queued = h.addQueued('later')
      if (stopReason !== undefined) h.emit('agent_end', { messages: [{ role: 'assistant', stopReason }] })
      h.emit('agent_settled')
      await dispatchGap()
      h.bridge.dispatchNextLocalFollowUp(h.backend)
      await dispatchGap()
      expect(h.prompt).toHaveBeenCalledTimes(2)
      expect(h.runStore.get(firstId)?.state).not.toBe('completed')
      expect(h.backend.activeRunId).toBe(queued.id)
      await h.runStore.flush()
    }
  )

  it.each(['checkpoint', 'listener'] as const)(
    'advances one FIFO after a rejected %s receipt actually ends, retaining diagnostics', async source => {
      const h = await harness()
      const receipt = deferred<void>()
      const diagnostic = vi.spyOn(console, 'error').mockImplementation(() => undefined)
      if (source === 'checkpoint') Object.assign(h.bridge, { refreshRunCheckpoint: vi.fn(() => receipt.promise) })
      else Object.assign(h.bridge, { runCompletedListeners: new Set([() => receipt.promise]) })
      await h.bridge.send('first')
      h.emit('agent_start')
      const next = h.addQueued('next')
      const remaining = h.addQueued('remaining')
      h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
      h.emit('agent_settled')
      await dispatchGap()
      expect(h.prompt).toHaveBeenCalledTimes(1)
      receipt.reject(new Error('cleanup failed'))
      await dispatchGap()
      expect(diagnostic).toHaveBeenCalled()
      diagnostic.mockRestore()
      expect(h.prompt).toHaveBeenCalledTimes(2)
      expect(h.backend.activeRunId).toBe(next.id)
      expect(h.runStore.get(remaining.id)?.state).toBe('queued')
      await h.runStore.flush()
    }
  )

  it.each([
    ['checkpointCreatePromise', 'error'], ['checkpointRefreshPromise', 'error'],
    ['checkpointCreatePromise', 'aborted'], ['checkpointRefreshPromise', 'aborted']
  ] as const)('holds %s after ended %s until its actual receipt closes', async (slot, reason) => {
    const h = await harness()
    const receipt = deferred<void>()
    await h.bridge.send('first')
    h.emit('agent_start')
    h.backend[slot] = receipt.promise as never
    void receipt.promise.then(() => { h.backend[slot] = undefined })
    const next = h.addQueued('next')
    const remaining = h.addQueued('remaining')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: reason, content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    receipt.resolve()
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(2)
    expect(h.backend.activeRunId).toBe(next.id)
    expect(h.runStore.get(remaining.id)?.state).toBe('queued')
    await h.runStore.flush()
  })

  it.each(['state', 'preparation'] as const)('retains an unsent item without spinning after %s fails before invocation', async source => {
    const h = await harness()
    const first = h.addQueued('first')
    h.addQueued('second')
    if (source === 'state') h.getState.mockRejectedValueOnce(new Error('state unavailable'))
    else vi.spyOn(h.bridge, 'prepareQueuedRunForDispatch').mockImplementationOnce(() => { throw new Error('preparation failed') })
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await h.backend.localQueueDispatchPromise
    await dispatchGap()
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await dispatchGap()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.getState).toHaveBeenCalledTimes(1)
    expect(h.backend.localFollowUps?.[0].runId).toBe(first.id)
    expect(h.runStore.get(first.id)?.dispatchedAt).toBeUndefined()
    expect(h.runStore.get(first.id)?.state).toBe('queued')
    await h.bridge.send('explicit new input')
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'error', content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenNthCalledWith(2, 'first', [])
    expect(h.backend.activeRunId).toBe(first.id)
    await h.runStore.flush()
  })

  it('resumes Enter and Tab in order after standalone manual compaction without an agent turn', async () => {
    const h = await harness()
    h.backend.queueAutoReady = false
    h.emit('compaction_start', { reason: 'manual' })
    const accepted = vi.fn()
    await h.bridge.send('first', [], () => {}, accepted)
    await h.bridge.queue('second')
    expect(accepted).toHaveBeenCalledWith('queued')
    expect(h.prompt).not.toHaveBeenCalled()
    h.emit('compaction_end', { reason: 'manual' })
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledExactlyOnceWith('first', [])
    expect(h.getState).toHaveBeenCalledOnce()
    h.emit('agent_start')
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenNthCalledWith(2, 'second', [])
    await h.runStore.flush()
  })

  it('waits for the owning turn after automatic compaction before dispatching Enter', async () => {
    const h = await harness()
    await h.bridge.send('original')
    h.emit('agent_start')
    h.emit('compaction_start', { reason: 'threshold' })
    h.getState.mockClear()
    await h.bridge.send('next')
    expect(h.getState).not.toHaveBeenCalled()
    h.emit('compaction_end', { reason: 'threshold' })
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenNthCalledWith(2, 'next', [])
    await h.runStore.flush()
  })

  it('does not let a late queued RPC receipt borrow settlement across an independent compaction generation', async () => {
    const h = await harness()
    const receipt = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => receipt.promise)
    h.addQueued('first')
    const remaining = h.addQueued('remaining')
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    const dispatch = h.backend.localQueueDispatchPromise!
    await dispatchGap()
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'error', content: [] }] })
    h.emit('agent_settled')
    h.emit('compaction_start')
    h.emit('compaction_end', { reason: 'manual' })
    receipt.resolve('started')
    await dispatch
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.runStore.get(remaining.id)?.state).toBe('queued')
    await h.runStore.flush()
  })

  it('requires actual normal settle and completion listeners before auto dispatch', async () => {
    const h = await harness()
    const gate = deferred<void>()
    Object.assign(h.bridge, { runCompletedListeners: new Set([() => gate.promise]) })
    await h.bridge.send('first')
    h.emit('agent_start')
    h.addQueued('later')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.backend.runCompletionPromise).toBeDefined()
    gate.resolve()
    await dispatchGap()
    expect(h.prompt).toHaveBeenLastCalledWith('later', [])
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it.each(['rpc-first', 'completion-first'] as const)(
    'pumps one follow-up after normal settle only when both pending leases close (%s)', async (order) => {
      const h = await harness()
      const rpc = deferred<Disposition>()
      const completion = deferred<void>()
      h.prompt.mockImplementationOnce(() => rpc.promise)
      Object.assign(h.bridge, { refreshRunCheckpoint: vi.fn(() => completion.promise) })
      const first = h.addQueued('first')
      const second = h.addQueued('second')
      const third = h.addQueued('third')
      h.bridge.dispatchNextLocalFollowUp(h.backend)
      const dispatch = h.backend.localQueueDispatchPromise!
      await dispatchGap()
      h.emit('agent_start')
      // Task snapshots are display state, not queue completion evidence or gates.
      h.emit('entry_appended', { entry: { type: 'custom', customType: 'pion-task-state', data: {
        native: 'pion', tasks: [{ id: 1, subject: 'unfinished task', status: 'pending' }], nextId: 2
      } } })
      h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
      h.emit('agent_settled')
      await dispatchGap()
      expect(h.runStore.get(first.id)?.state).toBe('completed')
      expect(h.backend.localQueueDispatchPromise).toBe(dispatch)
      expect(h.prompt).toHaveBeenCalledTimes(1)
      if (order === 'rpc-first') {
        rpc.resolve('started')
        await dispatch
        await dispatchGap()
        expect(h.backend.runCompletionPromise).toBeDefined()
        expect(h.prompt).toHaveBeenCalledTimes(1)
        completion.resolve()
      } else {
        completion.resolve()
        await dispatchGap()
        expect(h.backend.localQueueDispatchPromise).toBe(dispatch)
        expect(h.prompt).toHaveBeenCalledTimes(1)
        rpc.resolve('started')
        await dispatch
      }
      await dispatchGap()
      expect(h.prompt).toHaveBeenNthCalledWith(2, 'second', [])
      expect(h.prompt).toHaveBeenCalledTimes(2)
      expect(h.backend.activeRunId).toBe(second.id)
      expect(h.runStore.get(third.id)?.state).toBe('queued')
      await h.runStore.flush()
    }
  )

  it('does not pump a new generation when an older settled auto-dispatch RPC closes', async () => {
    const h = await harness()
    const rpc = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => rpc.promise)
    h.addQueued('first')
    const remaining = h.addQueued('remaining')
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    const dispatch = h.backend.localQueueDispatchPromise!
    await dispatchGap()
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
    h.emit('agent_settled')
    await dispatchGap()
    h.emit('agent_start')
    rpc.resolve('handled')
    await dispatch
    await dispatchGap()
    expect(h.backend.busy).toBe(true)
    expect(h.backend.activeRunId).toBeUndefined()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.runStore.get(remaining.id)?.state).toBe('queued')
    await h.runStore.flush()
  })

  it('retains the ended interrupted run but never persists an empty-queue dispatch lock', async () => {
    const h = await harness()
    await h.bridge.send('interrupted task')
    const original = h.backend.activeRunId!
    h.emit('agent_start')
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.backend.queueAutoReady).toBe(true)
    await h.runStore.flush()
    const restored = new RunStore(h.runStore.filePath)
    await restored.load()
    expect(restored.get(original)?.state).toBe('interrupted')
    await h.bridge.queue('new input')
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it.each(['checkpoint', 'listener'] as const)(
    'dispatches one item only after the last actual %s closes with RPC already settled', async last => {
      const h = await harness()
      await h.bridge.send('interrupted task')
      h.emit('agent_start')
      h.emit('agent_settled')
      await dispatchGap()
      const checkpoint = deferred<void>()
      const listener = deferred<void>()
      const completedListener = vi.fn(() => listener.promise)
      Object.assign(h.bridge, {
        refreshRunCheckpoint: vi.fn(() => checkpoint.promise),
        runCompletedListeners: new Set([completedListener])
      })
      await h.bridge.send('manual recovery')
      expect(h.backend.promptDispatch).toBeUndefined()
      const queued = h.addQueued('next')
      const remaining = h.addQueued('remaining')
      h.emit('agent_start')
      h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
      h.emit('agent_settled')
      await dispatchGap()
      expect(h.backend.localFollowUps).toHaveLength(2)
      expect(h.prompt).toHaveBeenCalledTimes(2)
      expect(h.backend.runCompletionPromise).toBeDefined()
      expect(completedListener).not.toHaveBeenCalled()
      if (last === 'checkpoint') listener.resolve()
      checkpoint.resolve()
      await dispatchGap()
      expect(completedListener).toHaveBeenCalledTimes(1)
      if (last === 'listener') {
        expect(h.prompt).toHaveBeenCalledTimes(2)
        expect(h.backend.runCompletionPromise).toBeDefined()
        listener.resolve()
        await dispatchGap()
      }
      expect(h.backend.runCompletionPromise).toBeUndefined()
      expect(h.prompt).toHaveBeenCalledTimes(3)
      expect(h.backend.activeRunId).toBe(queued.id)
      expect(h.runStore.get(remaining.id)?.state).toBe('queued')
      await h.runStore.flush()
    }
  )

  it.each(['owner', 'client', 'generation', 'promise'] as const)(
    'does not let old completion cleanup dispatch after %s changes', async change => {
      const h = await harness()
      const listener = deferred<void>()
      Object.assign(h.bridge, { runCompletedListeners: new Set([() => listener.promise]) })
      await h.bridge.send('first')
      h.emit('agent_start')
      const queued = h.addQueued('next')
      h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
      h.emit('agent_settled')
      await dispatchGap()
      expect(h.backend.runCompletionPromise).toBeDefined()
      if (change === 'owner') h.pool.set(h.backend.key, { ...h.backend })
      else if (change === 'client') h.backend.client = { ...h.backend.client } as BackendRecord['client']
      else if (change === 'generation') { h.emit('compaction_start'); h.emit('compaction_end') }
      else h.backend.runCompletionPromise = Promise.resolve()
      listener.resolve()
      await dispatchGap()
      expect(h.prompt).toHaveBeenCalledTimes(1)
      expect(h.runStore.get(queued.id)?.state).toBe('queued')
      await h.runStore.flush()
    }
  )

  it('manual promotion sends one item and its real settlement automatically advances the remaining FIFO', async () => {
    const h = await harness()
    h.backend.queueAutoReady = false
    const selected = h.addQueued('selected')
    const remaining = h.addQueued('remaining')
    await h.bridge.sendQueuedMessage({ runId: selected.id, cwd: selected.cwd, sessionFile: selected.sessionPath }, 7)
    expect(h.prompt).toHaveBeenCalledWith('selected', [])
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.runStore.get(selected.id)?.state).toBe('completed')
    expect(h.backend.activeRunId).toBe(remaining.id)
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it('explicit run resume waits for real settlement before advancing FIFO', async () => {
    const h = await harness()
    await h.bridge.send('interrupted task')
    const sourceId = h.backend.activeRunId!
    h.emit('agent_start')
    h.emit('agent_settled')
    const queued = h.addQueued('after resume')
    const resumed = await h.bridge.resumeRun(sourceId)
    expect(resumed.recoveredFromRunId).toBe(sourceId)
    expect(h.backend.queueAutoReady).toBe(false)
    expect(h.runStore.get(queued.id)?.state).toBe('queued')
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenLastCalledWith('after resume', [])
    await h.runStore.flush()
  })

  it('sends Enter directly while preserving existing follow-ups', async () => {
    const h = await harness()
    const queued = h.addQueued('稍后处理')
    await h.bridge.send('立即发送')
    expect(h.prompt).toHaveBeenCalledWith('立即发送', [])
    expect(h.steer).not.toHaveBeenCalled()
    expect(h.backend.localFollowUps?.map((item) => item.runId)).toEqual([queued.id])
    await h.runStore.flush()
  })

  it.each(['send', 'queue'] as const)('releases event-free handled %s without synthesizing a run completion', async (method) => {
    const h = await harness()
    h.prompt.mockResolvedValue('handled')
    await h.bridge[method]('/consumed')
    expect(h.backend.busy).toBe(false)
    expect(h.backend.activeRunId).toBeUndefined()
    expect(h.runs()[0]).toMatchObject({ state: 'discarded', stopReason: 'input-handled' })
    expect(h.runs()[0].agentStartedAt).toBeUndefined()
    expect(h.runs()[0].usage.total).toBe(0)
    await h.bridge.send('next')
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it.each(['started', 'queued'] as const)('keeps %s acceptance busy until normal events settle', async (disposition) => {
    const h = await harness()
    h.prompt.mockResolvedValue(disposition)
    await h.bridge.send('work')
    expect(h.backend.busy).toBe(true)
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
    h.emit('agent_settled')
    expect(h.backend.busy).toBe(false)
    expect(h.runs()[0].state).toBe('completed')
    await h.runStore.flush()
  })

  it.each(['started', 'handled'] as const)('does not reopen a fast-finished run on late %s acceptance', async (disposition) => {
    const h = await harness()
    h.prompt.mockImplementation(async () => {
      h.emit('agent_start')
      h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
      h.emit('agent_settled')
      return disposition
    })
    await h.bridge.send('fast')
    expect(h.backend.busy).toBe(false)
    expect(h.backend.activeRunId).toBeUndefined()
    expect(h.runs()[0].state).toBe('completed')
    await h.runStore.flush()
  })

  it('does not release an independently started extension run on handled', async () => {
    const h = await harness()
    const queued = h.addQueued('local only')
    h.prompt.mockImplementation(async () => { h.emit('agent_start'); return 'handled' })
    await h.bridge.send('/extension')
    expect(h.backend.busy).toBe(true)
    expect(h.backend.activeRunId).toBeUndefined()
    expect(h.runStore.get(queued.id)?.state).toBe('queued')
    expect(h.prompt).toHaveBeenCalledTimes(1)
    await h.runStore.flush()
  })

  it('does not let an independent start after fast settlement adopt a local queued ledger', async () => {
    const h = await harness()
    const queued = h.addQueued('not yet dispatched')
    h.prompt.mockImplementation(async () => {
      h.emit('agent_start')
      h.emit('agent_settled')
      h.emit('agent_start')
      return 'handled'
    })
    await h.bridge.send('/extension')
    expect(h.backend.busy).toBe(true)
    expect(h.backend.activeRunId).toBeUndefined()
    expect(h.runStore.get(queued.id)?.state).toBe('queued')
    expect(h.prompt).toHaveBeenCalledTimes(1)
    await h.runStore.flush()
  })

  it('does not auto-advance after handled without actual settlement', async () => {
    const h = await harness()
    const first = h.addQueued('first')
    const second = h.addQueued('second')
    h.prompt.mockResolvedValue('handled')
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await dispatchGap()
    while (h.backend.localQueueDispatchPromise) await h.backend.localQueueDispatchPromise
    expect(h.prompt).toHaveBeenNthCalledWith(1, 'first', [])
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.runStore.get(first.id)?.state).toBe('discarded')
    expect(h.runStore.get(second.id)?.state).toBe('queued')
    expect(h.backend.pendingRunIds).toEqual([second.id])
    expect(h.backend.queueAutoReady).toBe(false)
    expect(h.backend.busy).toBe(false)
    expect(h.backend.localQueueDispatching).toBe(false)
    await h.runStore.flush()
  })

  it.each(['auto', 'promoted'] as const)('isolates a rejected %s RPC without requeuing or releasing busy', async (path) => {
    const h = await harness()
    const queued = h.addQueued('same')
    const remaining = h.addQueued('same')
    h.prompt.mockRejectedValueOnce(new Error('network disconnected'))
    if (path === 'auto') {
      h.bridge.dispatchNextLocalFollowUp(h.backend)
      await h.backend.localQueueDispatchPromise
    } else await expect(h.bridge.sendQueuedMessage({ runId: queued.id, cwd: queued.cwd, sessionFile: queued.sessionPath }, 7)).rejects.toThrow('network disconnected')
    expect(h.backend.activeRunId).toBe(queued.id)
    expect(h.backend.busy).toBe(true)
    expect(h.backend.localFollowUps?.map((item) => item.runId)).toEqual([remaining.id])
    expect(h.backend.pendingRunIds).not.toContain(queued.id)
    expect(h.runStore.get(queued.id)).toMatchObject({ state: 'interrupted', dispatchedAt: expect.any(Number),
      interruptedAt: expect.any(Number) })
    expect(h.runStore.get(queued.id)?.settledAt).toBeUndefined()
    expect(h.backend.queueAutoReady).toBe(false)
    await h.bridge.send('new')
    expect(h.prompt).toHaveBeenCalledTimes(1)
    h.emit('agent_start')
    expect(h.backend.activeRunId).toBe(queued.id)
    expect(h.runStore.get(queued.id)?.state).toBe('running')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.backend.busy).toBe(true)
    expect(h.backend.activeRunId).toBe(remaining.id)
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it('closes handled explicit queue promotion without waiting for settled', async () => {
    const h = await harness()
    const queued = h.addQueued('/handled')
    h.prompt.mockResolvedValue('handled')
    await h.bridge.sendQueuedMessage({ runId: queued.id, cwd: queued.cwd, sessionFile: queued.sessionPath }, 7)
    expect(h.runStore.get(queued.id)?.state).toBe('discarded')
    expect(h.backend.pendingRunIds).toEqual([])
    expect(h.backend.busy).toBe(false)
    await h.runStore.flush()
  })

  it.each(['direct', 'promoted'] as const)('removes handled %s steering without closing the current run', async (path) => {
    const h = await harness()
    await h.bridge.send('active')
    h.emit('agent_start')
    const activeId = h.backend.activeRunId
    h.state.isStreaming = true
    h.steer.mockResolvedValue('handled')
    const queued = path === 'promoted' ? h.addQueued('steer') : undefined
    if (queued) await h.bridge.sendQueuedMessage({ runId: queued.id, cwd: queued.cwd, sessionFile: queued.sessionPath }, 7)
    else await h.bridge.send('steer')
    expect(h.backend.busy).toBe(true)
    expect(h.backend.activeRunId).toBe(activeId)
    expect(h.backend.directSteering).toEqual([])
    expect(h.backend.companionRunIds ?? []).toEqual([])
    if (queued) expect(h.runStore.get(queued.id)?.state).toBe('discarded')
    expect(h.runStore.get(activeId!)?.state).toBe('running')
    await h.runStore.flush()
  })

  it('does not remove a newer same-text steering marker after the original queue entry was consumed', async () => {
    const h = await harness()
    await h.bridge.send('active')
    h.emit('agent_start')
    h.state.isStreaming = true
    const result = deferred<'handled' | 'queued'>()
    h.steer.mockImplementationOnce(() => result.promise)
    const first = h.bridge.send('same text')
    await dispatchGap()
    h.emit('queue_update', { steering: [], followUp: [] })
    h.emit('agent_start')
    await h.bridge.send('same text')
    result.resolve('handled')
    await first
    expect(h.backend.directSteering).toEqual(['same text'])
    expect(h.backend.rawQueue?.steering).toEqual(['same text'])
    expect(h.backend.busy).toBe(true)
    await h.runStore.flush()
  })

  it('does not close a newer run when an earlier finished prompt finally returns handled', async () => {
    const h = await harness()
    const result = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => result.promise)
    const first = h.bridge.send('first')
    await dispatchGap()
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
    h.emit('agent_settled')
    await dispatchGap()
    await h.bridge.send('new run')
    expect(h.backend.localFollowUps?.map(item => item.text)).toEqual(['new run'])
    // Only a real new lifecycle, not a second send during pending RPC, owns busy.
    h.emit('agent_start')
    const activeId = h.backend.activeRunId
    result.resolve('handled')
    await first
    expect(h.backend.activeRunId).toBe(activeId)
    expect(h.backend.busy).toBe(true)
    expect(activeId).toBeUndefined()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.backend.localFollowUps?.map(item => item.text)).toEqual(['new run'])
    await h.runStore.flush()
  })

  it('settles only the original backend when selection changes before handled response', async () => {
    const h = await harness()
    const result = deferred<Disposition>()
    h.prompt.mockImplementation(() => result.promise)
    const sending = h.bridge.send('/handled')
    await dispatchGap()
    const other = { ...h.backend, key: 'other', activeRunId: 'other-active', busy: true }
    h.pool.set(other.key, other)
    h.bridge.activeKey = other.key
    result.resolve('handled')
    await sending
    expect(h.backend.busy).toBe(false)
    expect(other.busy).toBe(true)
    expect(other.activeRunId).toBe('other-active')
    await h.runStore.flush()
  })

  it.each(['send', 'queue', 'auto', 'promoted'] as const)(
    'preserves event-owned busy/ledger on late %s rejection after extension start', async (path) => {
      const h = await harness()
      const result = deferred<Disposition>()
      h.prompt.mockImplementationOnce(() => result.promise)
      const queued = path === 'auto' || path === 'promoted' ? h.addQueued('dispatch') : undefined
      let sending: Promise<void>
      if (path === 'auto') {
        h.bridge.dispatchNextLocalFollowUp(h.backend)
        sending = h.backend.localQueueDispatchPromise!
      } else if (path === 'promoted') sending = h.bridge.sendQueuedMessage({ runId: queued!.id, cwd: queued!.cwd, sessionFile: queued!.sessionPath }, 7)
      else sending = h.bridge[path]('/extension')
      // Attach rejection handling before deliberately rejecting the RPC.
      const observed = sending.catch((error: unknown) => error)
      await dispatchGap()
      const activeId = h.backend.activeRunId!
      h.emit('agent_start')
      h.emit('compaction_start')
      result.reject(new Error('late RPC rejection'))
      await observed
      expect(h.backend.busy).toBe(true)
      expect(h.backend.compacting).toBe(true)
      expect(h.backend.activeRunId).toBe(activeId)
      expect(h.runStore.get(activeId)?.state).toBe('running')
      if (queued) expect(h.backend.localFollowUps).toEqual([])
      await h.runStore.flush()
    }
  )

  it.each(['resume', 'repair'] as const)('preserves event-owned state on late %s prompt rejection', async (path) => {
    const h = await harness()
    const result = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => result.promise)
    let sending: Promise<RunOperation | null>
    if (path === 'resume') {
      const source = h.addQueued('interrupted source')
      h.runStore.update(source.id, (run) => { run.state = 'interrupted' })
      sending = h.bridge.resumeRun(source.id)
    } else {
      const sessionPath = join(h.backend.cwd, 'session.jsonl')
      h.backend.sessionPath = sessionPath
      h.bridge.activeSessionPath = sessionPath
      const repairState = { ...h.state, sessionFile: sessionPath }
      h.getState.mockResolvedValueOnce(repairState)
      Object.assign(h.bridge, {
        backendKeysBySessionPath: new Map([[sessionPath, h.backend.key]]),
        pendingRequests: new PendingRequestStore({ pushToolPermissionRequests: vi.fn(), pushExtensionUiRequests: vi.fn() }),
        assertSessionNotQuarantined: vi.fn()
      })
      sending = h.bridge.startVerificationRepair(sessionPath, h.backend.cwd, 'repair')
    }
    const observed = sending.catch((error: unknown) => error)
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    const activeId = h.backend.activeRunId!
    h.emit('agent_start')
    h.emit('compaction_start')
    result.reject(new Error('late recovery rejection'))
    await observed
    expect(h.backend.busy).toBe(true)
    expect(h.backend.compacting).toBe(true)
    expect(h.backend.activeRunId).toBe(activeId)
    expect(h.runStore.get(activeId)?.state).toBe('running')
    await h.runStore.flush()
  })

  it.each(['settled', 'new-run', 'replacement'] as const)(
    'does not rewrite terminal or newer ownership on late reject after %s', async (phase) => {
      const h = await harness()
      const result = deferred<Disposition>()
      h.prompt.mockImplementationOnce(() => result.promise)
      const sending = h.bridge.send('first').catch((error: unknown) => error)
      await dispatchGap()
      const firstId = h.backend.activeRunId!
      let replacement: BackendRecord | undefined
      if (phase === 'replacement') {
        replacement = { ...h.backend, activeRunId: 'new-owner', busy: true, compacting: true }
        h.pool.set(h.backend.key, replacement)
      } else {
        h.emit('agent_start')
        h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop' }] })
        h.emit('agent_settled')
        await dispatchGap()
        if (phase === 'new-run') {
          await h.bridge.send('new run')
          expect(h.backend.localFollowUps?.map(item => item.text)).toEqual(['new run'])
          h.emit('agent_start')
        }
      }
      const activeId = h.backend.activeRunId
      result.reject(new Error('late rejection'))
      await sending
      expect(h.runStore.get(firstId)?.state).toBe(phase === 'replacement' ? 'dispatching' : 'completed')
      if (replacement) {
        expect(replacement).toMatchObject({ activeRunId: 'new-owner', busy: true, compacting: true })
      } else {
        expect(h.backend.activeRunId).toBe(activeId)
        expect(h.backend.busy).toBe(phase === 'new-run')
        if (activeId) expect(h.runStore.get(activeId)?.state).toBe('dispatching')
      }
      await h.runStore.flush()
    }
  )

  it.each(['send', 'queue', 'auto', 'promoted'] as const)(
    'does not dispatch %s using stale idle getState after start and compaction', async (path) => {
      const h = await harness()
      const result = deferred<typeof h.state>()
      h.getState.mockImplementationOnce(() => result.promise)
      const queued = path === 'auto' || path === 'promoted' ? h.addQueued('queued') : undefined
      let sending: Promise<void>
      if (path === 'auto') {
        h.bridge.dispatchNextLocalFollowUp(h.backend)
        sending = h.backend.localQueueDispatchPromise!
      } else if (path === 'promoted') sending = h.bridge.sendQueuedMessage({ runId: queued!.id, cwd: queued!.cwd, sessionFile: queued!.sessionPath }, 7)
      else sending = h.bridge[path]('stale input')
      const observed = sending.catch((error: unknown) => error)
      await dispatchGap()
      h.emit('agent_start')
      h.emit('compaction_start')
      result.resolve({ ...h.state })
      await observed
      expect(h.prompt).not.toHaveBeenCalled()
      expect(h.backend.busy).toBe(true)
      expect(h.backend.compacting).toBe(true)
      expect(h.backend.activeRunId).toBeUndefined()
      if (queued) {
        expect(h.backend.localFollowUps?.map((item) => item.runId)).toEqual([queued.id])
        expect(h.runStore.get(queued.id)?.state).toBe('queued')
      } else if (path === 'queue') {
        expect(await observed).toBeUndefined()
        expect(h.runs()).toHaveLength(1)
        expect(h.runs()[0]).toMatchObject({ state: 'queued', prompt: { message: 'stale input', images: [] } })
        expect(h.backend.localFollowUps).toEqual([{ runId: h.runs()[0].id, text: 'stale input', images: [] }])
      } else expect(h.runs()).toEqual([])
      await h.runStore.flush()
    }
  )

  it.each(['auto', 'promoted'] as const)(
    'restores only the unsent %s ledger when compaction reenters preparation before dispatch', async (path) => {
      const h = await harness()
      const queued = h.addQueued('prepared but unsent')
      const remaining = h.addQueued('prepared but unsent')
      const original = h.bridge.prepareQueuedRunForDispatch.bind(h.bridge)
      const preparation = vi.spyOn(h.bridge, 'prepareQueuedRunForDispatch').mockImplementationOnce((backend, runId) => {
        original(backend, runId)
        expect(h.runStore.get(runId)?.state).toBe('dispatching')
        expect(h.prompt).not.toHaveBeenCalled()
        // Preparation is synchronous; reenter before its dispatch lease check.
        h.emit('compaction_start')
      })
      let sending: Promise<void>
      if (path === 'auto') {
        h.bridge.dispatchNextLocalFollowUp(h.backend)
        sending = h.backend.localQueueDispatchPromise!
      } else sending = h.bridge.sendQueuedMessage({ runId: queued.id, cwd: queued.cwd, sessionFile: queued.sessionPath }, 7)
      const observed = sending.catch((error: unknown) => error)
      await observed
      expect(preparation).toHaveBeenCalledExactlyOnceWith(h.backend, queued.id)
      expect(h.prompt).not.toHaveBeenCalled()
      expect(h.steer).not.toHaveBeenCalled()
      expect(h.runStore.get(queued.id)?.state).toBe('queued')
      expect(h.runStore.get(queued.id)?.dispatchedAt).toBeUndefined()
      expect(h.runStore.get(remaining.id)).toEqual(remaining)
      expect(h.backend.localFollowUps?.map((item) => item.runId)).toEqual([queued.id, remaining.id])
      expect(h.backend.activeRunId).toBeUndefined()
      expect(h.backend.busy).toBe(true)
      expect(h.backend.compacting).toBe(true)
      expect(h.backend.localQueueDispatching).toBe(false)
      await h.runStore.flush()
    }
  )

  it.each(['send', 'queue'] as const)('does not dispatch %s after mode preparation starts independent work', async (method) => {
    const h = await harness()
    h.backend.modePrimed = 'plan'
    const result = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => result.promise)
    const observed = h.bridge[method]('unsent work').catch((error: unknown) => error)
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledWith('/plan exit')
    h.emit('agent_start')
    h.emit('compaction_start')
    result.reject(new Error('mode RPC late rejection'))
    await observed
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.runs()).toEqual([])
    expect(h.backend.busy).toBe(true)
    expect(h.backend.compacting).toBe(true)
    await h.runStore.flush()
  })

  it('keeps the prompt reservation recoverable when a second message is locally queued', async () => {
    const h = await harness()
    const result = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => result.promise)
    const first = h.bridge.send('first').catch((error: unknown) => error)
    await dispatchGap()
    const activeId = h.backend.activeRunId!
    await h.bridge.queue('local second')
    result.reject(new Error('event-free failure'))
    await first
    expect(h.backend.busy).toBe(true)
    expect(h.runStore.get(activeId)?.state).toBe('interrupted')
    expect(h.runStore.get(activeId)?.dispatchedAt).toEqual(expect.any(Number))
    expect(h.backend.localFollowUps?.map((item) => item.text)).toEqual(['local second'])
    await h.runStore.flush()
  })

  it.each([
    ['direct', 'queued'], ['direct', 'reject'], ['promoted', 'queued'], ['promoted', 'reject']
  ] as const)('holds a pending %s steering RPC after SDK settlement until it really %s', async (path, outcome) => {
    const h = await harness()
    await h.bridge.send('active')
    h.emit('agent_start')
    h.state.isStreaming = true
    const receipt = deferred<'queued' | 'handled'>()
    h.steer.mockImplementationOnce(() => receipt.promise)
    const queued = path === 'promoted' ? h.addQueued('inserted') : undefined
    const sending = (path === 'direct' ? h.bridge.send('inserted')
      : h.bridge.sendQueuedMessage({ runId: queued!.id, cwd: queued!.cwd, sessionFile: queued!.sessionPath }, 7)).catch((error: unknown) => error)
    await dispatchGap()
    const remaining = h.addQueued('remaining')
    h.state.isStreaming = false
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'error', content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.backend.steeringDispatchPromises?.size).toBe(1)
    expect(h.backend.runCompletionPromise).toBeDefined()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    if (outcome === 'reject') receipt.reject(new Error('late steering transport failure'))
    else receipt.resolve('queued')
    await sending
    await dispatchGap()
    expect(h.backend.steeringDispatchPromises?.size).toBe(0)
    expect(h.prompt).toHaveBeenCalledTimes(2)
    expect(h.backend.activeRunId).toBe(remaining.id)
    expect(h.runStore.list({ limit: 100 }).filter(run => run.state === 'queued')).toEqual([])
    await h.runStore.flush()
  })

  it('does not expose an uncertain direct insertion as an unsent queue item', async () => {
    const h = await harness()
    await h.bridge.send('active')
    h.emit('agent_start')
    h.state.isStreaming = true
    const result = deferred<'queued' | 'handled'>()
    h.steer.mockImplementationOnce(() => result.promise)
    const sending = h.bridge.send('inserted').catch((error: unknown) => error)
    await dispatchGap()
    h.emit('queue_update', { steering: ['inserted'], followUp: [] })
    result.reject(new Error('network disconnected'))
    await sending
    expect(h.backend.directSteering).toEqual(['inserted'])
    expect(h.backend.queueAutoReady).toBe(false)
    expect(h.backend.busy).toBe(true)
    expect(h.backend.localFollowUps ?? []).toEqual([])
    await h.runStore.flush()
  })

  it('does not delete a new same-text steering marker on late rejection', async () => {
    const h = await harness()
    await h.bridge.send('active')
    h.emit('agent_start')
    h.state.isStreaming = true
    const result = deferred<'queued' | 'handled'>()
    h.steer.mockImplementationOnce(() => result.promise)
    const first = h.bridge.send('same').catch((error: unknown) => error)
    await dispatchGap()
    h.emit('queue_update', { steering: [], followUp: [] })
    await h.bridge.send('same')
    result.reject(new Error('late steering rejection'))
    await first
    expect(h.backend.directSteering).toEqual(['same'])
    expect(h.backend.rawQueue?.steering).toEqual(['same'])
    expect(h.backend.busy).toBe(true)
    await h.runStore.flush()
  })

  it('does not requeue a promoted steering item consumed before its late rejection', async () => {
    const h = await harness()
    await h.bridge.send('active')
    h.emit('agent_start')
    h.state.isStreaming = true
    const queued = h.addQueued('same')
    const result = deferred<'queued' | 'handled'>()
    h.steer.mockImplementationOnce(() => result.promise)
    const promoted = h.bridge.sendQueuedMessage({ runId: queued.id, cwd: queued.cwd, sessionFile: queued.sessionPath }, 7).catch((error: unknown) => error)
    await dispatchGap()
    h.emit('queue_update', { steering: [], followUp: [] })
    await h.bridge.send('same')
    result.reject(new Error('late steering rejection'))
    await promoted
    expect(h.backend.localFollowUps).toEqual([])
    expect(h.backend.directSteering).toEqual(['same'])
    expect(h.backend.companionRunIds).toContain(queued.id)
    expect(h.runStore.get(queued.id)?.state).toBe('running')
    await h.runStore.flush()
  })

  it.each(['completed', 'failed'] as const)('preserves an already %s queued-card ledger on manual steering', async (terminal) => {
    const h = await harness()
    await h.bridge.send('active')
    h.emit('agent_start')
    h.state.isStreaming = true
    const queued = h.addQueued('already ran')
    h.runStore.update(queued.id, (run) => {
      run.state = terminal
      run.dispatchedAt = 1
      run.usage.total = 12
      run.tools.push({ toolCallId: 'tool', name: 'read', state: 'completed', startedAt: 1 })
    })
    const before = h.runStore.get(queued.id)
    await expect(h.bridge.sendQueuedMessage({ runId: queued.id, cwd: queued.cwd, sessionFile: queued.sessionPath }, 7)).rejects.toThrow('排队消息已被发送或移除')
    expect(h.runStore.get(queued.id)).toEqual(before)
    expect(h.steer).not.toHaveBeenCalled()
    await h.runStore.flush()
  })

  it('retains a rejected promoted steering input as unknown, not unsent', async () => {
    const h = await harness()
    await h.bridge.send('active')
    h.emit('agent_start')
    h.state.isStreaming = true
    const first = h.addQueued('same')
    const second = h.addQueued('same')
    h.steer.mockRejectedValueOnce(new Error('network disconnected'))
    await expect(h.bridge.sendQueuedMessage({ runId: first.id, cwd: first.cwd, sessionFile: first.sessionPath }, 7)).rejects.toThrow('network disconnected')
    expect(h.backend.localFollowUps?.map((item) => item.runId)).toEqual([second.id])
    expect(h.backend.pendingRunIds).not.toContain(first.id)
    expect(h.backend.companionRunIds).toContain(first.id)
    expect(h.runStore.get(first.id)).toMatchObject({ state: 'interrupted', dispatchedAt: expect.any(Number) })
    expect(h.backend.busy).toBe(true)
    expect(h.backend.queueAutoReady).toBe(false)
    expect(h.backend.directSteering).toEqual(['same'])
    const snapshots = h.wireSend.mock.calls.map(([, event]) => event).filter(event => event.type === 'queue_update')
    expect(snapshots.at(-1)?.steering).toEqual([])
    await h.runStore.flush()
  })

  it.each(['auto', 'promoted'] as const)('does not misclassify an internal %s lease rejection as an invoked RPC', async (path) => {
    const h = await harness()
    const queued = h.addQueued('unsent')
    const internals = h.bridge as unknown as { dispatchPrompt(...args: unknown[]): Promise<void> }
    const original = internals.dispatchPrompt.bind(internals)
    vi.spyOn(internals, 'dispatchPrompt').mockImplementationOnce(async (...args) => {
      h.emit('compaction_start')
      await original(...args)
    })
    if (path === 'auto') {
      h.bridge.dispatchNextLocalFollowUp(h.backend)
      await h.backend.localQueueDispatchPromise
    } else await expect(h.bridge.sendQueuedMessage({ runId: queued.id, cwd: queued.cwd, sessionFile: queued.sessionPath }, 7)).rejects.toThrow()
    expect(h.prompt).not.toHaveBeenCalled()
    expect(h.runStore.get(queued.id)?.state).toBe('queued')
    expect(h.runStore.get(queued.id)?.dispatchedAt).toBeUndefined()
    expect(h.backend.localFollowUps?.map((item) => item.runId)).toEqual([queued.id])
    expect(h.backend.busy).toBe(true)
    await h.runStore.flush()
  })

  it.each(['auto', 'promoted'] as const)('does not let late rejected %s RPCs rewrite a replacement owner', async (path) => {
    const h = await harness()
    const first = h.addQueued('same')
    const second = h.addQueued('same')
    const result = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => result.promise)
    let sending: Promise<void>
    if (path === 'auto') {
      h.bridge.dispatchNextLocalFollowUp(h.backend)
      sending = h.backend.localQueueDispatchPromise!
    } else sending = h.bridge.sendQueuedMessage({ runId: first.id, cwd: first.cwd, sessionFile: first.sessionPath }, 7)
    const observed = sending.catch((error: unknown) => error)
    await dispatchGap()
    const replacement = { ...h.backend, activeRunId: 'new-owner', busy: true }
    h.pool.set(h.backend.key, replacement)
    const before = h.runStore.get(first.id)
    result.reject(new Error('old RPC rejection'))
    await observed
    expect(h.runStore.get(first.id)).toEqual(before)
    expect(replacement.activeRunId).toBe('new-owner')
    expect(replacement.busy).toBe(true)
    expect(h.backend.localFollowUps?.map((item) => item.runId)).toEqual([second.id])
    await h.runStore.flush()
  })

  it.each(['dispatchedAt', 'agentStartedAt', 'tools'] as const)('restores only truly unsent IDs, excluding queued records with %s evidence', async (evidence) => {
    const h = await harness()
    const old = h.addQueued('same')
    const unsent = h.addQueued('same')
    const duplicate = h.addQueued('same')
    const images = [{ type: 'image' as const, data: 'AA==', mimeType: 'image/png' }]
    h.runStore.update(unsent.id, (run) => { run.prompt.images = images })
    h.runStore.update(old.id, (run) => {
      if (evidence === 'tools') run.tools.push({ toolCallId: 'real-tool', name: 'read', state: 'completed', startedAt: 1 })
      else run[evidence] = 1
      run.usage.total = 12
    })
    await h.runStore.flush()
    const restored = new RunStore(h.runStore.filePath)
    await restored.load()
    Object.assign(h.bridge, { runStore: restored })
    h.backend.localFollowUps = []
    h.backend.pendingRunIds = []
    h.bridge.restoreQueuedRuns(h.backend)
    h.bridge.restoreQueuedRuns(h.backend)
    expect(h.backend.localFollowUps).toHaveLength(2)
    expect(h.backend.localFollowUps?.map((item) => item.runId)).toEqual(expect.arrayContaining([unsent.id, duplicate.id]))
    expect(h.backend.localFollowUps?.find((item) => item.runId === unsent.id)?.images).toEqual(images)
    expect(restored.get(old.id)).toMatchObject({ state: 'interrupted', usage: { total: 12 } })
    if (evidence === 'tools') expect(restored.get(old.id)?.tools).toHaveLength(1)
    else expect(restored.get(old.id)?.[evidence]).toBe(1)
    expect(h.prompt).not.toHaveBeenCalled()
    await restored.flush()
  })

  it.each(['send', 'idle queue', 'promoted'] as const)('holds the actual %s RPC through an early SDK settle', async path => {
    const h = await harness()
    const receipt = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => receipt.promise)
    let sending: Promise<void>
    if (path === 'promoted') {
      const queued = h.addQueued('first')
      sending = h.bridge.sendQueuedMessage({ runId: queued.id, cwd: queued.cwd, sessionFile: queued.sessionPath }, 7)
    } else sending = path === 'send' ? h.bridge.send('first') : h.bridge.queue('first')
    await dispatchGap()
    await h.bridge.queue('second')
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.backend.promptDispatch).toBeDefined()
    expect(h.backend.busy).toBe(true)
    receipt.resolve('started')
    await sending
    await dispatchGap()
    expect(h.backend.promptDispatch).toBeUndefined()
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it.each([
    ['RPC first', 'error'], ['settled first', 'error'],
    ['RPC first', 'aborted'], ['settled first', 'aborted'],
    ['RPC first', 'stop'], ['settled first', 'stop']
  ] as const)('advances exactly one FIFO after both real receipts close (%s, %s)', async (order, reason) => {
    const h = await harness()
    const receipt = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => receipt.promise)
    const sending = h.bridge.send('original')
    await dispatchGap()
    const originalId = h.backend.activeRunId!
    h.emit('agent_start')
    const queued = h.addQueued('next')
    const remaining = h.addQueued('remaining')
    if (order === 'RPC first') { receipt.resolve('started'); await sending }
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: reason, content: [] }] })
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    h.emit('agent_settled')
    await dispatchGap()
    if (order === 'settled first') {
      expect(h.prompt).toHaveBeenCalledTimes(1)
      expect(h.backend.promptDispatch).toBeDefined()
      receipt.resolve('started')
      await sending
      await dispatchGap()
    }
    expect(h.prompt).toHaveBeenCalledTimes(2)
    expect(h.runStore.get(originalId)?.state).toBe(reason === 'error' ? 'failed' : reason === 'aborted' ? 'aborted' : 'completed')
    expect(h.backend.activeRunId).toBe(queued.id)
    expect(h.runStore.get(remaining.id)?.state).toBe('queued')
    await h.runStore.flush()
  })

  it.each(['fulfilled', 'rejected'] as const)('waits for actual abort %s after owned settlement before sending one FIFO item', async outcome => {
    const h = await harness()
    const receipt = deferred<void>()
    Object.assign(h.backend.client, { abort: vi.fn(() => receipt.promise) })
    await h.bridge.send('original')
    h.emit('agent_start')
    const next = h.addQueued('next')
    const remaining = h.addQueued('remaining')
    const aborting = h.bridge.abort()
    const result = outcome === 'rejected' ? expect(aborting).rejects.toThrow('abort rejected') : aborting
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'aborted', content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.backend.busy).toBe(true)
    expect(h.backend.controlDispatchPromises?.size).toBe(1)
    if (outcome === 'rejected') receipt.reject(new Error('abort rejected'))
    else receipt.resolve()
    await result
    await dispatchGap()
    expect(h.backend.controlDispatchPromises?.size).toBe(0)
    expect(h.prompt).toHaveBeenCalledTimes(2)
    expect(h.backend.activeRunId).toBe(next.id)
    expect(h.runStore.get(remaining.id)?.state).toBe('queued')
    await h.runStore.flush()
  })

  it.each(['abort-first', 'completion-first'] as const)('includes late abort beyond the captured settlement receipt list (%s)', async order => {
    const h = await harness()
    const completion = deferred<void>()
    const receipt = deferred<void>()
    Object.assign(h.bridge, { refreshRunCheckpoint: vi.fn(() => completion.promise) })
    Object.assign(h.backend.client, { abort: vi.fn(() => receipt.promise) })
    await h.bridge.send('original')
    h.emit('agent_start')
    h.addQueued('next')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    const aborting = h.bridge.abort()
    if (order === 'abort-first') {
      receipt.resolve()
      await aborting
    } else completion.resolve()
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.backend.busy).toBe(true)
    if (order === 'abort-first') completion.resolve()
    else receipt.resolve()
    await aborting
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it('registers abort before synchronous SDK settlement emitted inside abort()', async () => {
    const h = await harness()
    const receipt = deferred<void>()
    Object.assign(h.backend.client, { abort: vi.fn(() => {
      h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'aborted', content: [] }] })
      h.emit('agent_settled')
      return receipt.promise
    }) })
    await h.bridge.send('original')
    h.emit('agent_start')
    h.addQueued('next')
    const aborting = h.bridge.abort()
    await dispatchGap()
    expect(h.backend.controlDispatchPromises?.size).toBe(1)
    expect(h.backend.runCompletionPromise).toBeDefined()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    receipt.resolve()
    await aborting
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it('does not let primary prompt cleanup release busy while actual abort still owns the slot', async () => {
    const h = await harness()
    const primary = deferred<Disposition>()
    const receipt = deferred<void>()
    h.prompt.mockImplementationOnce(() => primary.promise)
    Object.assign(h.backend.client, { abort: vi.fn(() => receipt.promise) })
    const sending = h.bridge.send('original')
    await dispatchGap()
    h.emit('agent_start')
    h.addQueued('next')
    const aborting = h.bridge.abort()
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'aborted', content: [] }] })
    h.emit('agent_settled')
    primary.resolve('started')
    await sending
    await dispatchGap()
    expect(h.backend.promptDispatch).toBeUndefined()
    expect(h.backend.busy).toBe(true)
    expect(h.prompt).toHaveBeenCalledTimes(1)
    receipt.resolve()
    await aborting
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it('holds an unknown abort indefinitely despite SDK idle, and fulfilled abort alone cannot dispatch', async () => {
    const h = await harness()
    const receipt = deferred<void>()
    Object.assign(h.backend.client, { abort: vi.fn(() => receipt.promise) })
    await h.bridge.send('original')
    h.emit('agent_start')
    h.addQueued('next')
    const aborting = h.bridge.abort()
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'aborted', content: [] }] })
    await dispatchGap()
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await dispatchGap()
    expect(h.backend.controlDispatchPromises?.size).toBe(1)
    expect(h.backend.busy).toBe(true)
    expect(h.prompt).toHaveBeenCalledTimes(1)
    receipt.resolve()
    await aborting
    await dispatchGap()
    expect(h.backend.busy).toBe(true)
    expect(h.prompt).toHaveBeenCalledTimes(1)
    h.emit('agent_settled')
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(2)
    await h.runStore.flush()
  })

  it.each(['backend', 'client', 'generation'] as const)('ignores late abort cleanup after %s replacement', async change => {
    const h = await harness()
    const completion = deferred<void>()
    const receipt = deferred<void>()
    Object.assign(h.bridge, { refreshRunCheckpoint: vi.fn(() => completion.promise) })
    Object.assign(h.backend.client, { abort: vi.fn(() => receipt.promise) })
    await h.bridge.send('original')
    h.emit('agent_start')
    h.addQueued('next')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    const aborting = h.bridge.abort()
    completion.resolve()
    await dispatchGap()
    if (change === 'backend') h.pool.set(h.backend.key, { ...h.backend, busy: true, activeRunId: 'replacement' })
    else if (change === 'client') h.backend.client = new Proxy(h.backend.client, {})
    else h.emit('compaction_start')
    receipt.resolve()
    await aborting
    await dispatchGap()
    expect(h.pool.get(h.backend.key)?.busy).toBe(true)
    expect(h.prompt).toHaveBeenCalledTimes(1)
    await h.runStore.flush()
  })

  it('advances after real settlement even if the pending RPC later rejects', async () => {
    const h = await harness()
    const receipt = deferred<Disposition>()
    h.prompt.mockImplementationOnce(() => receipt.promise)
    const sending = h.bridge.send('first')
    const failure = expect(sending).rejects.toThrow('transport failed')
    await dispatchGap()
    await h.bridge.queue('second')
    h.emit('agent_start')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: 'stop', content: [] }] })
    h.emit('agent_settled')
    await dispatchGap()
    receipt.reject(new Error('transport failed'))
    await failure
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(2)
    expect(h.backend.localFollowUps).toEqual([])
    await h.runStore.flush()
  })

  it.each(['error', 'aborted', 'stop'] as const)('never treats agent_end or idle as real settlement (%s)', async reason => {
    const h = await harness()
    await h.bridge.send('original')
    h.emit('agent_start')
    await h.bridge.queue('next')
    h.emit('agent_end', { messages: [{ role: 'assistant', stopReason: reason, content: [] }] })
    await dispatchGap()
    h.bridge.dispatchNextLocalFollowUp(h.backend)
    await dispatchGap()
    expect(h.prompt).toHaveBeenCalledTimes(1)
    expect(h.backend.busy).toBe(true)
    expect(h.backend.localFollowUps?.map(item => item.text)).toEqual(['next'])
    await h.runStore.flush()
  })

  it('ignores late handled responses from a replaced backend', async () => {
    const h = await harness()
    const result = deferred<Disposition>()
    h.prompt.mockImplementation(() => result.promise)
    const sending = h.bridge.send('/handled')
    await dispatchGap()
    const replacement = { ...h.backend, activeRunId: 'replacement-run', busy: true }
    h.pool.set(h.backend.key, replacement)
    result.resolve('handled')
    await sending
    expect(replacement.busy).toBe(true)
    expect(replacement.activeRunId).toBe('replacement-run')
    expect(h.runs()[0].state).toBe('dispatching')
    await h.runStore.flush()
  })
})
