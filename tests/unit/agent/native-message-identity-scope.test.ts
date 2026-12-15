import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { describe, expect, it, vi } from 'vitest'
import type { AgentSession, AgentSessionEvent, SessionMessageEntry } from '@earendil-works/pi-coding-agent'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { createMessageIdentities } from '../../../src/main/agent/message-identities'
import type { BackendRecord, BackendSessionInfoSnapshot } from '../../../src/main/agent/types'
import type { LiveMessageIdentityScope } from '../../../src/main/agent/live-session-state'
import { RunStore } from '../../../src/main/run-store'
import { PION_MESSAGE_IDENTITY_TYPE, type MessageIdentity } from '../../../src/shared/message-identities'
import { NATIVE_USER_APPEND_ENV, nativeUserAppendEvent } from '../../../src/host/native/conversation/history-live-evidence'

async function fixture(native = false) {
  const store = new RunStore(join(tmpdir(), `pion-identity-${randomUUID()}.json`))
  await store.load()
  const bridge = new AgentBridge(store, undefined, undefined, undefined, undefined, native ? {
    nativeScopedEvents: true, userDataPath: () => join(tmpdir(), 'pion-identity-profile'),
    sdkAgentDirPath: () => join(tmpdir(), 'pion-identity-sdk'),
    writeClipboardText: () => { throw new Error('unexpected clipboard action') },
    openExternal: () => { throw new Error('unexpected external action') }
  } : undefined)
  const internal = bridge as unknown as {
    backendPool: { add(backend: BackendRecord): void }
    historyRevision: number
    sessionSelectionGeneration: number
    sessionInfoSnapshots: WeakMap<BackendRecord, BackendSessionInfoSnapshot>
    attachBackendEvents(backend: BackendRecord): void
    querySessionInfo(backend: BackendRecord): Promise<unknown>
    captureLiveMessageIdentityScope(backend: BackendRecord, client: BackendRecord['client']): LiveMessageIdentityScope | undefined
    syncBackendSession(): Promise<unknown>
    refreshRunCheckpoint(): Promise<unknown>
    pushSessionInfo(): Promise<unknown>
    refreshSidebarSessions(): Promise<unknown>
    dispatchNextLocalFollowUp(backend: BackendRecord): void
    scheduleCapabilityApplications(): void
    applyCapabilitySettings(backend: BackendRecord, resourceGeneration: number): Promise<void>
  }
  for (const method of ['syncBackendSession', 'refreshRunCheckpoint', 'pushSessionInfo', 'refreshSidebarSessions'] as const) {
    vi.spyOn(internal, method).mockResolvedValue(undefined)
  }
  vi.spyOn(internal, 'dispatchNextLocalFollowUp').mockImplementation(() => undefined)
  const listeners: ((event: unknown) => void)[] = []
  const getState = vi.fn(async () => ({ sessionId: 'session', sessionFile: '/session',
    isStreaming: false, isCompacting: false, messageCount: 0, pendingMessageCount: 0 }))
  const client = { onEvent: (listener: (event: unknown) => void) => listeners.push(listener), getState }
  const epoch = {}
  const backend = { key: 'identity', cwd: '/project', sessionPath: '/session', phase: 'running',
    busy: false, compacting: false, pendingRunIds: [], startPromise: Promise.resolve(), client,
    capabilityNoticeEpoch: epoch,
    capability: { epoch, noticeClient: client, notice: { runtimeId: 'runtime', cwd: '/project', sessionPath: '/session' } }
  } as unknown as BackendRecord
  internal.backendPool.add(backend)
  internal.sessionInfoSnapshots = new WeakMap()
  internal.attachBackendEvents(backend)
  // This is the ordinary positive query used by native prepare, never a scope-triggered RPC.
  await internal.querySessionInfo(backend)
  getState.mockClear()
  const emit = (event: unknown) => listeners[0](event)
  const scope = () => internal.captureLiveMessageIdentityScope(backend, backend.client)
  const message = { role: 'assistant', content: [{ type: 'text', text: 'reply' }], _pionEntryInputId: 'source' }
  const lifecycle = () => {
    emit({ type: 'message_start', message })
    emit({ type: 'message_end', message })
  }
  const receipt = () => emit({ type: 'entry_appended', entry: { type: 'custom', customType: PION_MESSAGE_IDENTITY_TYPE,
    data: { version: 1, runtimeId: 'runtime', cwd: '/project', sessionId: 'session', sessionPath: '/session',
      inputId: 'source', entryId: 'disk', role: 'assistant' } } })
  const entryId = () => backend.liveState?.snapshot('/project', '/session').events
    .flatMap((event) => event.type === 'message_end' ? [(event.message as { _pionLiveEntryId?: string })._pionLiveEntryId] : [])
  return { internal, backend, client, getState, scope, emit, lifecycle, receipt, entryId }
}

function userAppend(scope: Partial<Pick<MessageIdentity, 'runtimeId' | 'cwd' | 'sessionId' | 'sessionPath'>> = {}) {
  const owner = { runtimeId: 'runtime', cwd: '/project', sessionId: 'session', sessionPath: '/session', ...scope }
  const message = { role: 'user' as const, timestamp: 42, content: [{ type: 'text' as const, text: 'first input' }] }
  return nativeUserAppendEvent({ type: 'message', id: 'first-entry', parentId: null,
    timestamp: '2026-01-01T00:00:00.000Z', message }, message, `${owner.runtimeId}:message:1`, owner)!
}

function emitUserLifecycle(h: Awaited<ReturnType<typeof fixture>>, append: ReturnType<typeof userAppend>) {
  for (const type of ['message_start', 'message_end']) {
    h.emit({ type, message: append.message, _pionSdkUserAppendSource: true })
  }
}

describe('native message identity scope from existing runtime receipts', () => {
  it('joins consecutive assistant messages to their SDK entries before tool completion and settlement', async () => {
    const h = await fixture(true)
    const send = vi.fn()
    Object.assign(h.internal, { win: { webContents: { send } } })
    const entries: SessionMessageEntry[] = []
    let emit!: (event: AgentSessionEvent) => void
    const manager = {
      getCwd: () => '/project', getSessionFile: () => '/session', getSessionId: () => 'session',
      getEntry: (id: string) => entries.find(entry => entry.id === id), getBranch: () => entries,
      appendMessage(message: SessionMessageEntry['message']) {
        const id = 'reply-' + entries.length
        entries.push({ type: 'message', id, message, parentId: entries.at(-1)?.id ?? null, timestamp: 'clock' })
        return id
      }
    }
    const session = { sessionManager: manager, subscribe(listener: typeof emit) {
      emit = listener
      return () => {}
    } } as unknown as AgentSession
    vi.stubEnv(NATIVE_USER_APPEND_ENV, '1')
    try { createMessageIdentities('runtime').attach(session) } finally { vi.unstubAllEnvs() }
    session.subscribe(event => h.emit(JSON.parse(JSON.stringify(event))))
    for (const text of ['A', 'B', 'B']) {
      // Pi emits a provisional copy at start and persists the final object after end.
      const message = { role: 'assistant', content: [{ type: 'text', text }], timestamp: 42,
        stopReason: 'toolUse' } as SessionMessageEntry['message']
      emit({ type: 'message_start', message: { ...message, content: [] } } as AgentSessionEvent)
      emit({ type: 'message_end', message })
      manager.appendMessage(message)
      await Promise.resolve()
      h.internal.sessionInfoSnapshots.delete(h.backend) // A background run can outlive its selected STATE.
    }
    const finals = send.mock.calls.map(([, event]) => event).filter(event => event.type === 'message_end')
    const ids = entries.map(entry => entry.id)
    expect(finals.map(event => event.message._pionNativeEntryId)).toEqual(ids)
    const replay = h.backend.liveState!.snapshot('/project', '/session').events
    expect(replay).toMatchObject(ids.flatMap(id => ['message_start', 'message_end'].map(type =>
      ({ type, message: { _pionNativeEntryId: id } }))))
    expect(new Set(finals.map(event => event.message._pionLiveMessageId)).size).toBe(3)
    expect(finals.map(event => event.message.content[0].text)).toEqual(['A', 'B', 'B'])
    expect(JSON.stringify(finals)).not.toContain('_pionSdkAssistantAppend')
    expect(h.getState).not.toHaveBeenCalled()
  })

  it('publishes the first user append once before streaming from the prepare cache without another state query', async () => {
    const h = await fixture(true)
    const send = vi.fn()
    Object.assign(h.internal, { win: { webContents: { send } } })
    const append = userAppend()
    emitUserLifecycle(h, append)
    h.emit(userAppend({ sessionId: 'other-session' }))
    expect(send).not.toHaveBeenCalled()
    expect(h.backend.liveState?.snapshot('/project', '/session').events ?? []).toEqual([])
    h.emit(append)
    const row = h.backend.liveState!.snapshot('/project', '/session').events[0]
    expect(row).toMatchObject({ type: 'message_start', message: { role: 'user', _pionNativeEntryId: 'first-entry' } })
    expect(send).toHaveBeenCalledTimes(1)
    if (!('message' in row)) throw new Error('native user row missing')
    expect(send.mock.calls[0][1]).toMatchObject({ type: 'message_end', message: row.message })
    h.emit(append)
    expect(send).toHaveBeenCalledTimes(1)
    expect(h.backend.liveState!.snapshot('/project', '/session').events).toEqual([row])
    expect(h.getState).not.toHaveBeenCalled()
  })

  it('publishes a resumed background append after capability replacement without refreshing its old STATE cache', async () => {
    const h = await fixture(true)
    const send = vi.fn()
    Object.assign(h.internal, { win: { webContents: { send } }, capabilitySettings: {},
      activeKey: 'foreground', activeCwd: '/other-project', activeSessionPath: '/foreground' })
    const old = h.internal.sessionInfoSnapshots.get(h.backend)!
    const capability = h.backend.capability!
    Object.assign(capability, { requestedRevision: 2, appliedRevision: 1, state: 'pending' })
    let finishReplacement!: () => void
    const replacement = new Promise<void>(resolve => { finishReplacement = resolve })
    const apply = vi.spyOn(h.internal, 'applyCapabilitySettings').mockImplementationOnce(async backend => {
      await replacement
      // Stand in for the SDK-backed apply, leaving the Bridge's actual epoch
      // publication and queue resumption in place on the same RpcClient.
      capability.notice = { ...capability.notice!, revision: 2, runtimeId: 'replacement' }
      backend.capabilityNoticeEpoch = capability.epoch
      capability.appliedRevision = 2
      capability.state = 'applied'
    })
    const append = userAppend({ runtimeId: 'replacement' })
    let resume!: () => void
    const resumed = new Promise<void>(resolve => { resume = resolve })
    const dispatch = vi.mocked(h.internal.dispatchNextLocalFollowUp).mockImplementationOnce(() => {
      emitUserLifecycle(h, append)
      resume()
    })
    h.internal.scheduleCapabilityApplications()
    await Promise.resolve()
    expect(capability.applyPromise).toBeDefined()
    h.emit(userAppend())
    expect(send).not.toHaveBeenCalled()
    finishReplacement()
    await resumed
    expect(apply).toHaveBeenCalledTimes(1)
    expect(dispatch).toHaveBeenCalledWith(h.backend)
    expect(capability.epoch).not.toBe(old.capabilityEpoch)
    expect(h.internal.sessionInfoSnapshots.get(h.backend)).toBe(old)
    expect(h.scope()).toBeUndefined()
    h.emit(userAppend()) // Same client and path, retired runtime.
    h.emit(userAppend({ runtimeId: 'replacement', sessionPath: '/foreground' }))
    h.emit(userAppend({ runtimeId: 'replacement', cwd: '/other-project' }))
    expect(send).not.toHaveBeenCalled()
    h.emit(append)
    h.emit(append)
    expect(send).toHaveBeenCalledTimes(1)
    expect(send.mock.calls[0][1]).toMatchObject({ type: 'message_end',
      message: { _pionNativeEntryId: 'first-entry', content: append.message.content },
      _pionLive: { cwd: '/project', sessionPath: '/session' } })
    expect(h.backend.liveState?.snapshot('/project', '/session').events).toMatchObject([
      { type: 'message_start', message: { _pionNativeEntryId: 'first-entry' } }
    ])
    expect(h.getState).not.toHaveBeenCalled()
  })

  it('feeds the positively cached runtime/session scope into actual root event projection', async () => {
    const h = await fixture()
    expect(h.scope()).toEqual({ runtimeId: 'runtime', cwd: '/project', sessionId: 'session', sessionPath: '/session' })
    h.lifecycle(); h.receipt()
    expect(h.entryId()).toEqual(['disk'])
    expect(h.getState).not.toHaveBeenCalled()
  })

  it.each(['client', 'noticeClient', 'runtime', 'epoch', 'noticeEpoch', 'selection', 'revision', 'cwd', 'noticePath',
    'backendPath', 'cachedPath', 'sessionFile', 'sessionId', 'noNotice', 'noCache'])(
    'keeps %s mismatch unknown without querying or trusting the receipt', async (kind) => {
      const h = await fixture()
      const capability = h.backend.capability!
      const cached = h.internal.sessionInfoSnapshots.get(h.backend)!
      switch (kind) {
        case 'client': h.backend.client = { ...h.client } as unknown as BackendRecord['client']; break
        case 'noticeClient': capability.noticeClient = {} as BackendRecord['client']; break
        case 'runtime': capability.notice!.runtimeId = 'replacement'; break
        case 'epoch': capability.epoch = {}; h.backend.capabilityNoticeEpoch = capability.epoch; break
        case 'noticeEpoch': h.backend.capabilityNoticeEpoch = {}; break
        case 'selection': h.internal.sessionSelectionGeneration++; break
        case 'revision': h.internal.historyRevision++; break
        case 'cwd': capability.notice!.cwd = '/other'; break
        case 'noticePath': capability.notice!.sessionPath = '/other'; break
        case 'backendPath': h.backend.sessionPath = '/other'; break
        case 'cachedPath': cached.sessionPath = '/other'; break
        case 'sessionFile': cached.info.sessionFile = '/other'; break
        case 'sessionId': cached.info.sessionId = ''; break
        case 'noNotice': capability.notice = undefined; break
        case 'noCache': h.internal.sessionInfoSnapshots.delete(h.backend); break
      }
      expect(h.scope()).toBeUndefined()
      h.lifecycle(); h.receipt()
      expect(h.entryId() ?? []).not.toContain('disk')
      expect(h.getState).not.toHaveBeenCalled()
    })

  it('rejects a prior notice and cache after a client replacement at the same path', async () => {
    const h = await fixture()
    h.backend.client = { ...h.client } as unknown as BackendRecord['client']
    h.internal.attachBackendEvents(h.backend)
    expect(h.scope()).toBeUndefined()
    // Old client packets are discarded before projection, including plausible receipts.
    h.lifecycle(); h.receipt()
    expect(h.entryId() ?? []).toEqual([])
    expect(h.getState).not.toHaveBeenCalled()
  })

  it('rejects runtime changes across a pending positive query and a later old notice', async () => {
    const h = await fixture()
    let release!: () => void
    const pending = new Promise<void>((resolve) => { release = resolve })
    h.getState.mockImplementationOnce(async () => {
      await pending
      return { sessionId: 'session', sessionFile: '/session', isStreaming: false,
        isCompacting: false, messageCount: 0, pendingMessageCount: 0 }
    })
    const query = h.internal.querySessionInfo(h.backend)
    h.backend.capability!.notice!.runtimeId = 'new-runtime'
    release(); await query
    expect(h.scope()).toBeUndefined()
    await h.internal.querySessionInfo(h.backend)
    expect(h.scope()?.runtimeId).toBe('new-runtime')
    h.backend.capability!.notice!.runtimeId = 'runtime'
    expect(h.scope()).toBeUndefined()
    h.getState.mockClear()
    h.lifecycle(); h.receipt()
    expect(h.entryId()).toEqual([undefined])
    expect(h.getState).not.toHaveBeenCalled()
  })

  it('does not upgrade notification-only cache to an identity scope', async () => {
    const h = await fixture()
    const cached = h.internal.sessionInfoSnapshots.get(h.backend)!
    h.internal.sessionInfoSnapshots.set(h.backend, { client: cached.client, cwd: cached.cwd,
      capability: cached.capability, capabilityEpoch: cached.capabilityEpoch, revision: cached.revision,
      sessionPath: cached.sessionPath, info: cached.info })
    expect(h.scope()).toBeUndefined()
    h.lifecycle(); h.receipt()
    expect(h.entryId()).toEqual([undefined])
    expect(h.getState).not.toHaveBeenCalled()
  })
})
