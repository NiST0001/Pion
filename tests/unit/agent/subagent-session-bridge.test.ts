import { EventEmitter } from 'node:events'
import { dirname, resolve, sep } from 'node:path'
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import type { AgentBridge as Bridge } from '../../../src/main/agent/agent-bridge'
import { LiveSessionProjection } from '../../../src/main/agent/live-session-state'
import type { BackendRecord } from '../../../src/main/agent/types'
import type { SubagentSessionStore } from '../../../src/main/agent/subagent-session-store'
import { SUBAGENT_SESSION_WIDGET_KEY, SUBAGENT_SESSION_RETENTION_MS } from '../../../src/shared/subagent-sessions'
import { IPC_EVENTS } from '../../../src/shared/ipc'
let AgentBridge: typeof import('../../../src/main/agent/agent-bridge').AgentBridge
let messageRevert: typeof import('../../../src/main/agent/message-revert')
const bridges: Bridge[] = []
const cwd = resolve('/project'), path = resolve('/sessions/parent.jsonl')
interface Internals {
  attachBackendEvents(backend: BackendRecord): void
  subagentSessions(): SubagentSessionStore
  observeSubagentProcessExit(backend: BackendRecord): void
  retireRuntimeSources(backend: BackendRecord, confirmed?: boolean): void
  markSubagentBackendGone(backend: BackendRecord, confirmed: boolean): void
  syncBackendSession(backend: BackendRecord): Promise<void>
  hiddenSubagentBackends?: Set<string>
  deletedSubagentParentPaths?: Set<string>
}
// Pinned SDK child: close follows exit and all three pipe closes.
class HistoryProcess extends EventEmitter {
  exitCode: number | null = null
  signalCode: NodeJS.Signals | null = null
  stdio = Array.from({ length: 3 }, () => Object.assign(new EventEmitter(), { closed: false }))

  finish(): void {
    this.exitCode = 0
    this.emit('exit', 0, null)
    for (const stream of this.stdio) {
      stream.closed = true
      stream.emit('close')
    }
    this.emit('close', this.exitCode, this.signalCode)
  }
}
function fixture(parentPath: string | null = path) {
  let listener!: (event: unknown) => void
  const child = new HistoryProcess()
  const forbidden = vi.fn(() => { throw new Error('Display read must not call SDK') })
  const client = { process: child, onEvent: (callback: typeof listener) => { listener = callback },
    start: forbidden, getState: forbidden, prompt: forbidden, stop: forbidden }
  const backend = { key: 'parent', cwd, sessionPath: parentPath ?? undefined, client, phase: 'running', busy: false,
    compacting: false, pendingRunIds: [], startPromise: Promise.resolve(), liveState: new LiveSessionProjection(),
    subagentViewNonce: 'nonce', usageBackendId: 'usage-backend', activeRunId: 'run' } as unknown as BackendRecord
  const pool = new Map([[backend.key, backend]])
  const send = vi.fn(), handleExtensionUiRequest = vi.fn(), respondToExtensionUi = vi.fn()
  const run = { state: 'running', cwd, sessionPath: path, usageBackendId: 'usage-backend', tools: [] }
  const runStore = { get: vi.fn(() => run), update: vi.fn((_id: string, update: (value: typeof run) => void) => update(run)),
    list: vi.fn(() => []), hasUnsettledSessionRuns: vi.fn(() => false) }
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    win: { webContents: { id: 7, send } }, backendPool: pool, activeKey: backend.key,
    stopping: false, runStore, handleExtensionUiRequest, respondToExtensionUi, desiredModes: new Map(),
    pushSessionInfo: vi.fn(), refreshSidebarSessions: vi.fn()
  }) as Bridge
  const trackBackendEvent = vi.spyOn(bridge as unknown as { trackBackendEvent: (backend: BackendRecord, event: unknown, type?: string) => void }, 'trackBackendEvent')
  bridges.push(bridge)
  const internals = bridge as unknown as Internals
  internals.attachBackendEvents(backend)
  const packet = (overrides = {}) => ({ type: 'extension_ui_request', method: 'setWidget',
    widgetKey: SUBAGENT_SESSION_WIDGET_KEY, widgetLines: [JSON.stringify({ version: 1, nonce: 'nonce',
      source: 'sdk:oneiron_subagents', runtimeId: 'runtime', id: 'child', parentToolCallId: 'call',
      parentSessionId: 'parent-sdk', parentSessionPath: path, cwd, name: 'worker', revision: 1,
      status: 'starting', truncated: false, rows: [{ id: 'row', kind: 'assistant', text: 'answer' }], ...overrides })] })
  const emit = (event: unknown) => listener(event)
  // Exercise the real root start -> trackBackendEvent -> native receipt flow.
  expect(backend.nativeToolReceipts).toBeUndefined()
  emit({ type: 'tool_execution_start', toolName: 'oneiron_subagents', toolCallId: 'call', args: { tasks: [] } })
  expect(backend.nativeToolReceipts?.get('call')).toMatchObject({ name: 'oneiron_subagents', state: 'running', runId: 'run' })
  trackBackendEvent.mockClear(); send.mockClear(); runStore.update.mockClear(); handleExtensionUiRequest.mockClear(); respondToExtensionUi.mockClear()
  const read = () => bridge.getSubagentSession('child', backend.liveState!.backendId, 7)
  const complete = (publish = emit) => { publish(packet()); publish(packet({ status: 'completed', revision: 2 })) }
  return { bridge, internals, backend, pool, send, trackBackendEvent, handleExtensionUiRequest, forbidden, child, client, run, runStore, respondToExtensionUi, packet, emit, read, complete }
}
function replaceBackend(h: ReturnType<typeof fixture>) {
  let listener!: (event: unknown) => void
  const child = new HistoryProcess()
  const client = { ...h.client, process: child, onEvent: (callback: typeof listener) => { listener = callback } }
  const backend = { ...h.backend, client, liveState: new LiveSessionProjection(), nativeToolReceipts: undefined,
    activeRunId: 'run', historyMutation: false, busy: false } as unknown as BackendRecord
  h.pool.set(backend.key, backend)
  h.internals.attachBackendEvents(backend)
  const emit = (event: unknown) => listener(event)
  emit({ type: 'tool_execution_start', toolName: 'oneiron_subagents', toolCallId: 'call', args: { tasks: [] } })
  return { backend, child, client, emit }
}
function prepareUndo(h: ReturnType<typeof fixture>, backend: BackendRecord) {
  backend.activeRunId = undefined
  backend.client = { ...backend.client,
    getState: vi.fn(async () => ({ sessionId: 'parent-sdk', sessionFile: path,
      isStreaming: false, isCompacting: false, pendingMessageCount: 0 })),
    getEntries: vi.fn(async () => ({ leafId: 'user', entries: [{ id: 'user', parentId: null,
      type: 'message', message: { role: 'user', content: [{ type: 'text', text: 'request' }] } }] })),
    stop: vi.fn(async () => {
      const process = (backend.client as unknown as { process: typeof h.child }).process
      process.finish()
    })
  } as unknown as BackendRecord['client']
  Object.assign(h.bridge, { activeSessionPath: path, sessionSelectionGeneration: 1, sessionOperationsInFlight: 0,
    historyRevision: 0, backendKeysBySessionPath: new Map([[path, backend.key]]),
    sessionManagers: new Map(), sessionManagerSignatures: new Map(),
    getPendingToolPermissionRequests: vi.fn(() => []), getPendingExtensionUiRequests: vi.fn(() => []),
    clearBackendToolPermissionRequests: vi.fn(), clearBackendExtensionUiRequests: vi.fn(),
    pushRunCheckpoint: vi.fn(), pushRunningSessionPaths: vi.fn(), refresh: vi.fn(async () => {}),
    ensureActiveBackend: vi.fn(async () => backend) })
  return { sessionPath: path, sessionId: 'parent-sdk', entryId: 'user', expectedLeafId: 'user' }
}
describe('subagent display bridge (no SDK sessions or process launches)', () => {
  beforeAll(async () => {
    vi.resetModules()
    ;({ AgentBridge } = await import('../../../src/main/agent/agent-bridge'))
    messageRevert = await import('../../../src/main/agent/message-revert')
  })
  afterEach(() => { for (const bridge of bridges.splice(0)) bridge.disposeSubagentSessions(); vi.restoreAllMocks() })
  afterAll(() => { vi.resetModules() })

  it('retires only the actual old runtime display source and native receipts after a successful replacement', () => {
    const h = fixture()
    h.emit(h.packet())
    const mark = vi.spyOn(h.internals.subagentSessions(), 'markRuntimeGone')
    h.internals.retireRuntimeSources(h.backend, false)
    expect(mark).toHaveBeenCalledExactlyOnceWith(h.backend.liveState!.backendId, 'runtime', false)
    expect(h.read()).toMatchObject({ status: 'cancelling' })
    expect(h.read()?.retentionRemainingMs).toBeUndefined()
    expect(h.backend.nativeToolReceipts?.size).toBe(1)
    h.internals.retireRuntimeSources(h.backend)
    expect(mark).toHaveBeenLastCalledWith(h.backend.liveState!.backendId, 'runtime', true)
    expect(h.read()).toMatchObject({ status: 'aborted', retentionRemainingMs: expect.any(Number) })
    expect(h.backend.nativeToolReceipts?.size).toBe(0)
    h.emit(h.packet({ id: 'retired-child' }))
    expect(h.bridge.getSubagentSession('retired-child', h.backend.liveState!.backendId, 7)).toBeNull()
    expect(h.forbidden).not.toHaveBeenCalled()
    const failedDisplay = fixture()
    failedDisplay.emit(failedDisplay.packet())
    vi.spyOn(failedDisplay.internals.subagentSessions(), 'markRuntimeGone').mockImplementation(() => { throw new Error('renderer gone') })
    expect(() => failedDisplay.internals.retireRuntimeSources(failedDisplay.backend)).not.toThrow()
    expect(failedDisplay.backend.nativeToolReceipts?.size).toBe(0)
  })

  it('reads and pushes display-only snapshots before root/live/billing/UI projection', () => {
    const h = fixture(), revision = h.backend.liveState!.revision
    h.emit(h.packet({ parentSessionPath: undefined })) // Main already knows the path at the first packet.
    expect(h.read()).toMatchObject({ parentSessionPath: path, status: 'starting' })
    h.emit(h.packet({ parentSessionPath: undefined, revision: 2, status: 'running' }))
    expect(h.read()?.rows[0].text).toBe('answer')
    expect(h.bridge.getSubagentSessions(7).sessions).toHaveLength(1)
    expect(h.send).toHaveBeenCalledWith(IPC_EVENTS.SubagentSessions, expect.objectContaining({ sessions: [expect.objectContaining({ id: 'child' })] }))
    expect(h.backend.liveState!.revision).toBe(revision)
    expect(h.trackBackendEvent).not.toHaveBeenCalled()
    expect(h.handleExtensionUiRequest).not.toHaveBeenCalled()
    expect(h.runStore.update).not.toHaveBeenCalled()
    expect(h.forbidden).not.toHaveBeenCalled()
  })
  it('display publication failure leaves the real parent receipt and execution untouched', () => {
    const h = fixture(), warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
    h.send.mockImplementation(() => { throw new Error('renderer gone') })
    expect(() => h.emit(h.packet())).not.toThrow()
    expect(warn).toHaveBeenCalledOnce()
    expect(h.backend.nativeToolReceipts?.get('call')).toMatchObject({ state: 'running', runId: 'run' })
    expect(h.forbidden).not.toHaveBeenCalled()
    expect(h.respondToExtensionUi).not.toHaveBeenCalled()
    h.send.mockReset()
    h.emit(h.packet({ revision: 2, status: 'completed' }))
    expect(h.read()?.status).toBe('completed')
    h.internals.retireRuntimeSources(h.backend)
    expect(h.backend.nativeToolReceipts?.size).toBe(0)
  })
  it('captured parent scope cannot use a different run path or silently alias source paths', () => {
    const h = fixture()
    const alias = `${dirname(path)}${sep}alias${sep}..${sep}parent.jsonl`
    expect(resolve(alias)).toBe(path)
    h.backend.sessionPath = alias
    h.emit(h.packet())
    expect(h.read()).toBeNull()
    h.backend.sessionPath = path
    h.emit(h.packet({ parentSessionPath: alias }))
    expect(h.read()).toBeNull()
    h.emit(h.packet())
    expect(h.read()?.parentSessionPath).toBe(path)
  })
  it('receipt saturation omits child display without inventing a native source', () => {
    const h = fixture()
    const receipts = h.backend.nativeToolReceipts!
    const receipt = receipts.get('call')!
    receipts.clear()
    for (let i = 0; i < 512; i++) receipts.set(`old-${i}`, { ...receipt, state: 'ended' })
    h.emit({ type: 'tool_execution_start', toolName: 'oneiron_subagents', toolCallId: 'call', args: { tasks: [] } })
    h.emit(h.packet())
    expect(receipts.has('call')).toBe(false)
    expect(h.respondToExtensionUi).not.toHaveBeenCalled()
    expect(h.bridge.getSubagentSessions(7).sessions).toEqual([])
  })
  it('rejects a nested same-name receipt before accepting private display', () => {
    const h = fixture()
    h.emit({ type: 'tool_execution_start', toolName: 'codemode', toolCallId: 'code', args: {} })
    h.emit({ type: 'tool_execution_start', toolName: 'oneiron_subagents', toolCallId: 'nested-call', parentToolCallId: 'code', args: {} })
    expect(h.backend.nativeToolReceipts?.get('nested-call')).toMatchObject({ parentId: 'code', rootId: 'code' })
    h.emit(h.packet({ parentToolCallId: 'nested-call' }))
    expect(h.read()).toBeNull()
  })
  it('discarded captured client drops private display', () => {
    const h = fixture()
    h.backend.client = {} as BackendRecord['client']
    h.emit(h.packet())
    expect(h.respondToExtensionUi).not.toHaveBeenCalled()
    expect(h.handleExtensionUiRequest).not.toHaveBeenCalled()
    expect(h.send).not.toHaveBeenCalled()
  })
  it('real root completion closes the receipt and cannot authorize another child', () => {
    const h = fixture()
    h.complete()
    Object.assign(h.bridge, { clearSubagentPermissions: vi.fn() })
    h.emit({ type: 'tool_execution_end', toolName: 'oneiron_subagents', toolCallId: 'call', result: {}, isError: false })
    expect(h.backend.nativeToolReceipts?.get('call')?.state).toBe('ended')
    const calls = h.runStore.update.mock.calls.length
    const revision = h.backend.liveState!.revision
    h.emit(h.packet({ id: 'too-late' }))
    expect(h.bridge.getSubagentSession('too-late', h.backend.liveState!.backendId, 7)).toBeNull()
    expect(h.runStore.update.mock.calls).toHaveLength(calls)
    expect(h.backend.liveState!.revision).toBe(revision)
    expect(h.read()?.status).toBe('completed')
  })
  it('always swallows malformed reserved packets, even without a nonce', () => {
    const h = fixture()
    h.backend.subagentViewNonce = undefined
    h.emit({ widgetKey: SUBAGENT_SESSION_WIDGET_KEY, type: 'message_update', usage: { input: 99 } })
    h.emit({ ...h.packet(), parentToolCallId: 'nested', widgetLines: ['not-json'] })
    expect(h.trackBackendEvent).not.toHaveBeenCalled()
    expect(h.handleExtensionUiRequest).not.toHaveBeenCalled()
    expect(h.send).not.toHaveBeenCalled()
    expect(h.bridge.getSubagentSessions(7).sessions).toEqual([])
  })
  it.each(['missing', 'closed', 'wrong-name', 'wrong-backend', 'missing-run', 'wrong-run-path', 'wrong-root', 'nested', 'old-run'])('requires a matching live native receipt: %s', (reason) => {
    const h = fixture(), receipt = h.backend.nativeToolReceipts!.get('call')!
    if (reason === 'missing') h.backend.nativeToolReceipts!.clear()
    if (reason === 'closed') receipt.state = 'ended'
    if (reason === 'wrong-name') receipt.name = 'codemode'
    if (reason === 'wrong-backend') receipt.backendId = 'old-backend'
    if (reason === 'missing-run') (h.bridge as unknown as { runStore: { get: () => unknown } }).runStore.get = () => undefined
    if (reason === 'wrong-run-path') h.run.sessionPath = '/other'
    if (reason === 'wrong-root') receipt.rootId = 'other-root'
    if (reason === 'nested') receipt.parentId = 'codemode-root'
    if (reason === 'old-run') h.backend.activeRunId = 'replacement-run'
    h.emit(h.packet())
    expect(h.read()).toBeNull()
  })
  it('backfills the real parent path without manufacturing a normal session or changing backend identity', async () => {
    const h = fixture(null), id = h.backend.liveState!.backendId
    h.backend.sessionPath = undefined
    h.emit(h.packet({ parentSessionPath: undefined }))
    expect(h.read()?.parentSessionPath).toBeUndefined()
    h.backend.sidebarPublishedSessionPath = path // avoid any normal sidebar/history scan
    h.backend.client = { ...h.client, getState: vi.fn(async () => ({ sessionFile: path, sessionId: 'parent-sdk' })) } as unknown as BackendRecord['client']
    Object.assign(h.bridge, { historyRevision: 0, backendKeysBySessionPath: new Map(),
      updateRunSession: vi.fn(), pushRunningSessionPaths: vi.fn(), restoreQueuedRuns: vi.fn(),
      listSessions: vi.fn(() => { throw new Error('Must not scan normal history') }) })
    await h.internals.syncBackendSession(h.backend)
    expect(h.read()).toMatchObject({ backendId: id, parentSessionPath: path })
    expect(h.forbidden).not.toHaveBeenCalled()
  })

  it('rejects other owners and reads long exact child IDs without SDK calls', () => {
    const h = fixture()
    expect(() => h.bridge.getSubagentSessions(8)).toThrow('所属主窗口')
    expect(() => h.bridge.getSubagentSession('child', 'backend', 8)).toThrow('所属主窗口')
    expect(() => h.bridge.getSubagentSession('', 'backend', 7)).toThrow('标识无效')
    const id = 'a'.repeat(257)
    h.emit(h.packet({ id }))
    const backendId = h.backend.liveState!.backendId
    expect(h.bridge.getSubagentSession(id, backendId, 7)?.id).toBe(id)
    expect(h.bridge.getSubagentSession(id.slice(1), backendId, 7)).toBeNull()
    expect(h.bridge.getSubagentSession('a\0b', backendId, 7)).toBeNull()
    expect(h.forbidden).not.toHaveBeenCalled()
  })
  it('fences replaced clients, evicted backends and history mutation', () => {
    const h = fixture()
    h.pool.delete(h.backend.key); h.emit(h.packet()); expect(h.read()).toBeNull()
    h.pool.set(h.backend.key, h.backend)
    h.backend.historyMutation = true; h.emit(h.packet()); expect(h.read()).toBeNull()
    h.backend.historyMutation = false
    h.backend.client = {} as BackendRecord['client']; h.emit(h.packet()); expect(h.read()).toBeNull()
  })
  it('logical stop and exit remain cancelling until captured stdio and actual RPCs close after eviction', async () => {
    const h = fixture()
    let resolveRpc!: () => void
    h.backend.controlDispatchPromises = new Set([new Promise<void>(resolve => { resolveRpc = resolve })])
    h.internals.observeSubagentProcessExit(h.backend)
    h.emit(h.packet())
    h.internals.markSubagentBackendGone(h.backend, false)
    expect(h.read()).toMatchObject({ status: 'cancelling' })
    expect(h.read()?.retentionRemainingMs).toBeUndefined()
    h.pool.delete(h.backend.key)
    const replacement = replaceBackend(h)
    const newBackend = replacement.backend.liveState!.backendId
    replacement.emit(h.packet())
    // The old captured process observer sees a replaced live projection too.
    h.backend.liveState = replacement.backend.liveState
    h.client.process = null as unknown as typeof h.child // SDK early pointer loss is not exit.
    expect(h.bridge.getSubagentSessions(7).sessions.find((session) => session.backendId !== newBackend)?.status).toBe('cancelling')
    h.child.exitCode = 0
    h.child.emit('exit', 0, null)
    expect(h.bridge.getSubagentSessions(7).sessions.find((session) => session.backendId !== newBackend)).toMatchObject({ status: 'cancelling' })
    expect(h.bridge.getSubagentSessions(7).sessions.find((session) => session.backendId !== newBackend)?.retentionRemainingMs).toBeUndefined()
    h.child.stdio.forEach(stream => { stream.closed = true })
    h.child.emit('close', 0, null)
    await Promise.resolve()
    expect(h.bridge.getSubagentSessions(7).sessions.find((session) => session.backendId !== newBackend)).toMatchObject({ status: 'cancelling' })
    expect(h.bridge.getSubagentSessions(7).sessions.find((session) => session.backendId !== newBackend)?.retentionRemainingMs).toBeUndefined()
    resolveRpc()
    for (let i = 0; i < 5; i++) await Promise.resolve()
    expect(h.bridge.getSubagentSessions(7).sessions.find((session) => session.backendId !== newBackend)).toMatchObject({ status: 'aborted', retentionRemainingMs: expect.any(Number) })
    expect(h.bridge.getSubagentSession('child', newBackend, 7)?.status).toBe('starting')
  })
  it('keeps cancelling after process/stdio close when an owned RPC reports closeUnknown', async () => {
    const h = fixture()
    h.backend.controlDispatchPromises = new Set([Promise.reject(Object.assign(new Error('RPC close unknown'), { closeUnknown: true }))])
    h.internals.observeSubagentProcessExit(h.backend)
    h.emit(h.packet())
    h.child.finish()
    for (let i = 0; i < 5; i++) await Promise.resolve()
    expect(h.read()).toMatchObject({ status: 'cancelling' })
    expect(h.read()?.retentionRemainingMs).toBeUndefined()
  })
  it('retains completed records across pool removal, expires them, and clears only on explicit dispose', () => {
    let now = 0
    vi.spyOn(performance, 'now').mockImplementation(() => now)
    const h = fixture()
    h.complete()
    h.pool.clear()
    expect(h.read()?.status).toBe('completed')
    now = SUBAGENT_SESSION_RETENTION_MS + 1
    expect(h.read()).toBeNull()
    expect(h.bridge.getSubagentSessions(7).sessions).toEqual([])
    h.bridge.disposeSubagentSessions()
    expect(h.read()).toBeNull()
  })
  it('hides all retained parent incarnations only after undo commits, and allows a new branch backend', async () => {
    const h = fixture(), oldId = h.backend.liveState!.backendId
    h.complete()
    const current = replaceBackend(h), currentId = current.backend.liveState!.backendId
    h.complete(current.emit)
    expect(h.bridge.getSubagentSessions(7).sessions).toHaveLength(2)
    const request = prepareUndo(h, current.backend)
    const commit = vi.spyOn(messageRevert, 'revertSessionMessage').mockImplementation(() => {
      expect(current.backend.client.stop).toHaveBeenCalledOnce()
      expect(current.child.exitCode).toBe(0)
      expect(current.child.stdio.every((stream) => stream.closed)).toBe(true)
      expect(h.bridge.getSubagentSessions(7).sessions).toHaveLength(2)
      return { sessionPath: path, sessionId: 'parent-sdk', entryId: 'user', previousLeafId: 'user', leafId: 'marker', text: 'request', images: [] }
    })
    const revision = h.bridge.getSubagentSessions(7).revision
    await h.bridge.revertMessage(request, 7)
    expect(commit).toHaveBeenCalledOnce()
    expect(h.bridge.getSubagentSessions(7)).toMatchObject({ sessions: [] })
    expect(h.bridge.getSubagentSessions(7).revision).toBeGreaterThan(revision)
    expect(h.bridge.getSubagentSession('child', oldId, 7)).toBeNull()
    expect(h.bridge.getSubagentSession('child', currentId, 7)).toBeNull()
    const next = replaceBackend(h), nextId = next.backend.liveState!.backendId
    h.complete(next.emit)
    expect(h.bridge.getSubagentSessions(7).sessions.map((session) => session.backendId)).toEqual([nextId])
    expect(h.bridge.getSubagentSession('child', nextId, 7)?.status).toBe('completed')
  })
  it('a failed durable undo does not hide existing children', async () => {
    const h = fixture()
    h.complete()
    const request = prepareUndo(h, h.backend)
    const commit = vi.spyOn(messageRevert, 'revertSessionMessage').mockImplementation(() => {
      expect(h.backend.client.stop).toHaveBeenCalledOnce()
      expect(h.child.exitCode).toBe(0)
      expect(h.child.stdio.every((stream) => stream.closed)).toBe(true)
      throw new Error('commit failed')
    })
    await expect(h.bridge.revertMessage(request, 7)).rejects.toThrow('commit failed')
    expect(commit).toHaveBeenCalledOnce()
    expect(h.bridge.getSubagentSessions(7).sessions).toHaveLength(1)
    expect(h.read()?.status).toBe('completed')
    expect(h.internals.hiddenSubagentBackends?.size ?? 0).toBe(0)
  })
  it('expiry wins over hidden detail reads while normal retained views survive', () => {
    let now = 0
    vi.spyOn(performance, 'now').mockImplementation(() => now)
    const h = fixture(), oldId = h.backend.liveState!.backendId
    h.complete()
    h.internals.hiddenSubagentBackends = new Set([oldId])
    now = SUBAGENT_SESSION_RETENTION_MS / 2
    const next = replaceBackend(h), nextId = next.backend.liveState!.backendId
    h.complete(next.emit)
    const revision = h.bridge.getSubagentSessions(7).revision
    now = SUBAGENT_SESSION_RETENTION_MS + 1
    expect(h.bridge.getSubagentSession('child', oldId, 7)).toBeNull()
    expect(h.internals.hiddenSubagentBackends?.has(oldId)).toBe(false)
    expect(h.bridge.getSubagentSessions(7).revision).toBeGreaterThan(revision)
    expect(h.bridge.getSubagentSession('child', nextId, 7)?.status).toBe('completed')
    expect(h.forbidden).not.toHaveBeenCalled()
  })
  it('hides old branch/backend and deleted parent without deleting retained store records', () => {
    const h = fixture()
    h.complete()
    h.internals.hiddenSubagentBackends = new Set([h.backend.liveState!.backendId])
    expect(h.read()).toBeNull()
    expect(h.bridge.getSubagentSessions(7).sessions).toEqual([])
    h.internals.hiddenSubagentBackends.clear()
    h.internals.deletedSubagentParentPaths = new Set([path])
    expect(h.read()).toBeNull()
    expect(h.bridge.getSubagentSessions(7).sessions).toEqual([])
  })
})
