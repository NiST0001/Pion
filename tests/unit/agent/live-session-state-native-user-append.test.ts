import type { AgentSession, AgentSessionEvent, ExtensionAPI, ExtensionContext, SessionEntry, SessionMessageEntry } from '@earendil-works/pi-coding-agent'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { NATIVE_USER_APPEND_ENTRY, NATIVE_USER_APPEND_ENV, nativeUserAppendStart } from '../../../src/host/native/conversation/history-live-evidence'
import { createConversationTiming } from '../../../src/main/agent/conversation-timing'
import { LiveSessionProjection } from '../../../src/main/agent/live-session-state'
import { createMessageIdentities } from '../../../src/main/agent/message-identities'
import { PION_MESSAGE_IDENTITY_TYPE } from '../../../src/shared/message-identities'

const user = () => ({ role: 'user' as const, timestamp: 42, content: [
  { type: 'text' as const, text: 'same text' }, { type: 'image' as const, mimeType: 'image/png', data: 'sdk-image-bytes' }
] })
const packet = (event: AgentSessionEvent): Record<string, unknown> => event as unknown as Record<string, unknown>
const afterAppend = (event: AgentSessionEvent) => Object.hasOwn(event, '_pionSdkUserAppend')

afterEach(() => vi.unstubAllEnvs())

function fakeSdk(flag = '1') {
  vi.stubEnv(NATIVE_USER_APPEND_ENV, flag)
  const scope = { runtimeId: 'runtime', cwd: '/project', sessionPath: '/sessions/test.jsonl', sessionId: 'session' }
  const entries: SessionEntry[] = []
  const listeners = new Set<(event: AgentSessionEvent) => void>()
  type Hook = (event: unknown, ctx: ExtensionContext) => void
  const hooks = new Map<string, Hook[]>()
  const emit = (event: AgentSessionEvent) => { for (const listener of [...listeners]) listener(event) }
  const next = () => ({ id: `e${entries.length}`, parentId: entries.at(-1)?.id ?? null, timestamp: 'entry-clock' })
  const actualAppend = vi.fn((message: SessionMessageEntry['message']) => {
    const entry: SessionMessageEntry = { ...next(), type: 'message', message }
    entries.push(entry)
    return entry.id
  })
  const manager = { appendMessage: actualAppend as (message: SessionMessageEntry['message']) => string,
    getEntry: (id: string) => entries.find(entry => entry.id === id), getBranch: () => entries,
    getLeafId: () => entries.at(-1)?.id ?? null, getCwd: () => scope.cwd,
    getSessionId: () => scope.sessionId, getSessionFile: () => scope.sessionPath }
  const session = { sessionManager: manager, subscribe: (listener: (event: AgentSessionEvent) => void) => {
    listeners.add(listener)
    return () => { listeners.delete(listener) }
  }, dispose: vi.fn(() => listeners.clear()) } as unknown as AgentSession
  const api = { on: (type: string, run: Hook) => hooks.set(type, [...(hooks.get(type) ?? []), run]),
    appendEntry: (customType: string, data: unknown) => {
      const entry = { ...next(), type: 'custom' as const, customType, data }
      entries.push(entry)
      emit({ type: 'entry_appended', entry })
    } } as unknown as ExtensionAPI
  const hook = (type: string, event: unknown = {}) => {
    for (const run of hooks.get(type) ?? []) run(event, { sessionManager: manager } as unknown as ExtensionContext)
  }
  const identities = createMessageIdentities(scope.runtimeId)
  const timing = createConversationTiming(scope.runtimeId)
  identities.extension(api); identities.attach(session)
  timing.extension(api); timing.attach(session)
  hook('session_start')
  const lifecycle = (type: 'message_start' | 'message_end', message: ReturnType<typeof user>) => {
    hook(type, { type, message })
    emit({ type, message })
  }
  // Exact SDK order: extensions, public message_end, then appendMessage.
  const accept = (message: ReturnType<typeof user>) => {
    lifecycle('message_start', message)
    lifecycle('message_end', message)
    return manager.appendMessage(message)
  }
  return { scope, entries, listeners, actualAppend, manager, session, emit, hook, lifecycle, accept }
}

function connectDisplay(h: ReturnType<typeof fakeSdk>, nativeDisplay = true) {
  const projection = new LiveSessionProjection()
  const sdkEvents: Record<string, unknown>[] = []
  const receipts: Record<string, unknown>[] = []
  const pushed: Record<string, unknown>[] = []
  const admit = (wire: Record<string, unknown>) => {
    const start = nativeUserAppendStart(wire, h.scope)
    if (!start) return
    projection.record(start, h.scope, nativeDisplay)
    const display = projection.annotateEvent(start).message
    if ('_pionNativeEntryId' in display && display._pionNativeEntryId === start[NATIVE_USER_APPEND_ENTRY]) pushed.push(display)
  }
  h.session.subscribe(event => {
    // Simulate RPC transport and the two Bridge lanes. Only the SDK lane may
    // reach runtime/accounting consumers; only the append lane makes user rows.
    const wire = JSON.parse(JSON.stringify(packet(event))) as Record<string, unknown>
    if (afterAppend(event)) { receipts.push(wire); admit(wire); return }
    sdkEvents.push(wire)
    if (!nativeDisplay || wire._pionSdkUserAppendSource !== true) projection.record(wire, h.scope, nativeDisplay)
  })
  const state = () => projection.snapshot(h.scope.cwd, h.scope.sessionPath).events
  return { projection, state, sdkEvents, receipts, pushed, admit }
}

describe('native SDK append display lane', () => {
  it('keeps native user appends and scoped SDK receipts working after 4096 lifetime identity owners', () => {
    const h = fakeSdk(), d = connectDisplay(h)
    for (let index = 0; index < 4100; index++) {
      d.projection.record({ type: 'agent_start' })
      const inputId = `assistant-${index}`, entryId = `assistant-entry-${index}`
      const message = { role: 'assistant', content: 'answer', _pionEntryInputId: inputId }
      const end = { type: 'message_end', message }
      d.projection.record({ type: 'message_start', message }, h.scope)
      d.projection.record(end, h.scope)
      d.projection.record({ type: 'entry_appended', entry: { type: 'custom', id: `identity-${index}`,
        customType: PION_MESSAGE_IDENTITY_TYPE, data: { version: 1, ...h.scope, inputId, entryId, role: 'assistant' } } }, h.scope)
      expect(d.projection.annotateEvent(end)).toMatchObject({ message: { _pionLiveEntryId: entryId } })
      d.projection.record({ type: 'agent_settled' })
    }
    h.emit({ type: 'agent_start' })
    const entryId = h.accept(user())
    expect(d.pushed).toHaveLength(1)
    expect(d.state()).toMatchObject([{ type: 'message_start', message: { _pionNativeEntryId: entryId,
      _pionEntryInputId: d.pushed[0]._pionEntryInputId } }])
    d.admit(d.receipts[0])
    expect(d.pushed).toHaveLength(1)
    expect(h.actualAppend).toHaveBeenCalledTimes(1)
  })

  it('retains a multi-frame native append in STATE with its original SDK entry', () => {
    const state = new LiveSessionProjection()
    const content = '界🙂'.repeat(180_000)
    state.record({ type: 'message_start', [NATIVE_USER_APPEND_ENTRY]: 'entry',
      message: { role: 'user', content, _pionEntryInputId: 'input' } }, undefined, true)
    const snapshot = state.snapshot('/project')
    expect(snapshot.truncated).toBeUndefined()
    expect(snapshot.events).toMatchObject([{ message: { content, _pionNativeEntryId: 'entry', _pionEntryInputId: 'input' } }])
  })

  it('keeps a retired native append from resurfacing after 4096 subsequent inputs', () => {
    const state = new LiveSessionProjection()
    const start = (i: number) => ({ type: 'message_start', [NATIVE_USER_APPEND_ENTRY]: `entry-${i}`,
      message: { role: 'user', content: 'hello', _pionEntryInputId: `input-${i}` } })
    for (let i = 0; i <= 4096; i++) {
      state.record({ type: 'agent_start' })
      state.record(start(i), undefined, true)
      state.record({ type: 'agent_settled' })
    }
    state.record({ type: 'agent_start' })
    state.record(start(0), undefined, true)
    state.record({ ...start(4097), [NATIVE_USER_APPEND_ENTRY]: 'entry-0' }, undefined, true)
    state.record({ ...start(0), [NATIVE_USER_APPEND_ENTRY]: 'entry-4097' }, undefined, true)
    expect(state.snapshot('/project').events).toEqual([])
    state.record(start(4097), undefined, true)
    expect(state.snapshot('/project').events).toHaveLength(1)
  })

  it('delivers two equal SDK inputs before streaming with real entry IDs, and retains timing through aborted settlement', () => {
    const h = fakeSdk(), d = connectDisplay(h)
    h.emit({ type: 'agent_start' }); h.emit({ type: 'turn_start' })
    const first = user(), second = user()
    for (const message of [first, second]) {
      const count = d.pushed.length
      h.lifecycle('message_start', message); h.lifecycle('message_end', message)
      expect(d.state()).toHaveLength(count)
      const entryId = h.manager.appendMessage(message)
      expect(h.manager.getEntry(entryId)).toMatchObject({ message })
      expect((h.manager.getEntry(entryId) as SessionMessageEntry).message).toBe(message)
      expect(d.pushed).toHaveLength(count + 1)
      expect(d.state().at(-1)).toMatchObject({ type: 'message_start', message: {
        role: 'user', timestamp: 42, _pionNativeEntryId: entryId, _pionLiveMessageId: d.pushed.at(-1)!._pionLiveMessageId
      } })
    }
    expect(d.pushed.map(m => m._pionNativeEntryId)).toEqual(['e0', 'e1'])
    expect(new Set(d.pushed.map(m => m._pionLiveMessageId)).size).toBe(2)
    expect(new Set(d.pushed.map(m => m._pionEntryInputId)).size).toBe(2)
    expect(d.pushed[0].content).toEqual([{ type: 'text', text: 'same text' }, { type: 'image', mimeType: 'image/png', data: '' }])
    expect(JSON.stringify(h.entries)).toContain('sdk-image-bytes')
    expect(JSON.stringify(d.state())).not.toContain('sdk-image-bytes')
    expect(d.sdkEvents.filter(e => e.type === 'message_end')).toMatchObject([
      { _pionSdkUserAppendSource: true, message: { _pionEntryInputId: d.pushed[0]._pionEntryInputId } },
      { _pionSdkUserAppendSource: true, message: { _pionEntryInputId: d.pushed[1]._pionEntryInputId } }
    ])
    const beforeReplay = d.state()
    d.admit(d.receipts[0]); d.admit(d.receipts[1])
    expect(d.pushed).toHaveLength(2)
    expect(d.state()).toEqual(beforeReplay)
    // The first model event may come immediately after append, with no turn_end.
    h.emit({ type: 'message_start', message: { role: 'assistant', content: [], timestamp: 43,
      api: 'openai-responses', provider: 'openai', model: 'test-model', stopReason: 'stop',
      usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } } })
    expect(d.state().map(e => e.type)).toEqual(['message_start', 'message_start', 'message_start'])
    h.hook('agent_settled', { aborted: true }); h.emit({ type: 'agent_settled', aborted: true })
    expect(d.state().slice(0, 2)).toMatchObject(['e0', 'e1'].map((_pionNativeEntryId, i) => ({ message: {
      _pionNativeEntryId, _pionLiveMessageId: d.pushed[i]._pionLiveMessageId, _pionTurnTiming: { outcome: 'aborted', startedAt: 42 }
    } })))
    h.emit({ type: 'agent_start' }); d.admit(d.receipts[0])
    expect(d.state()).toEqual([])
    expect(d.pushed).toHaveLength(2)
  })

  it('isolates reentrant unsubscribe, subscription and throwing display callbacks from the real append', () => {
    const h = fakeSdk()
    const late = vi.fn(), retired = vi.fn(), kept = vi.fn()
    let stop!: () => void, stopRetired!: () => void
    stop = h.session.subscribe(event => {
      if (!afterAppend(event)) return
      stop(); stopRetired()
      h.session.subscribe(late)
      throw new Error('observer failure')
    })
    stopRetired = h.session.subscribe(retired)
    h.session.subscribe(kept)
    expect(h.accept(user())).toBe('e0')
    expect(h.actualAppend).toHaveBeenCalledTimes(1)
    expect(kept.mock.calls.map(([event]) => event).filter(afterAppend)).toHaveLength(1)
    expect(retired.mock.calls.map(([event]) => event).filter(afterAppend)).toEqual([])
    expect(late).not.toHaveBeenCalled()
    expect(h.accept(user())).toBe('e1')
    expect(late.mock.calls.map(([event]) => event).filter(afterAppend)).toHaveLength(1)
  })

  it.each(['throw', 'different-object', 'off-branch', 'conflicting-entry', 'reentrant-append', 'scope', 'generation', 'shutdown', 'dispose'])(
    'keeps the SDK result but publishes no unproven display after %s', scenario => {
      const h = fakeSdk(), d = connectDisplay(h)
      h.actualAppend.mockImplementationOnce(message => {
        const entry: SessionMessageEntry = { type: 'message', id: 'e0', parentId: null, timestamp: 'entry-clock', message }
        h.entries.push(entry)
        switch (scenario) {
          case 'throw': throw new Error('persistence failed after SDK tree insertion')
          case 'off-branch': h.manager.getBranch = () => []; break
          case 'different-object': entry.message = { ...message }; break
          case 'conflicting-entry': h.entries.push({ ...entry }); break
          case 'reentrant-append': h.manager.appendMessage(message); break
          case 'scope': h.scope.sessionPath = '/other'; break
          case 'generation': h.hook('session_start'); break
          case 'shutdown': h.hook('session_shutdown'); break
          case 'dispose': h.session.dispose(); break
        }
        return entry.id
      })
      if (scenario === 'throw') expect(() => h.accept(user())).toThrow('persistence failed after SDK tree insertion')
      else expect(h.accept(user())).toBe('e0')
      expect(d.sdkEvents.filter(e => e.type === 'message_end')).toHaveLength(1)
      expect(d.receipts).toEqual([])
      expect(d.state()).toEqual([])
      if (scenario === 'dispose') expect(h.listeners.size).toBe(0)
    })

  it('keeps a cancelled input out of display and clears external private fields', () => {
    const h = fakeSdk(), d = connectDisplay(h)
    const cancelled = user()
    h.lifecycle('message_start', cancelled)
    h.emit({ type: 'agent_settled', aborted: true, _pionSdkUserAppend: {}, _pionSdkUserAppendSource: true } as AgentSessionEvent)
    expect(d.state()).toEqual([])
    expect(h.actualAppend).not.toHaveBeenCalled()
    expect(d.sdkEvents.at(-1)).toEqual({ type: 'agent_settled', aborted: true })
    h.emit({ type: 'message_end', message: cancelled, _pionSdkUserAppend: { entryId: 'external' } } as AgentSessionEvent)
    expect(d.sdkEvents.at(-1)).toMatchObject({ type: 'message_end', _pionSdkUserAppendSource: true })
    expect(d.receipts).toEqual([])
  })

  it('admits only the Bridge symbol, ignores already owned entry/input pairs, and keeps ordinary mode unchanged', () => {
    const h = fakeSdk(), d = connectDisplay(h)
    const id = h.accept(user())
    const start = nativeUserAppendStart(d.receipts[0], h.scope)!
    const unadmitted = new LiveSessionProjection()
    unadmitted.record(d.receipts[0], h.scope, true)
    expect(unadmitted.snapshot(h.scope.cwd, h.scope.sessionPath).events).toEqual([])
    expect(nativeUserAppendStart(d.receipts[0], { ...h.scope, sessionId: 'retired' })).toBeUndefined()
    for (const candidate of [start, { ...start, [NATIVE_USER_APPEND_ENTRY]: 'another-entry' },
      { ...start, message: { ...start.message, _pionEntryInputId: 'different-input', _pionNativeEntryId: id } }]) {
      d.projection.record(candidate, h.scope, true)
      expect(d.projection.annotateEvent(candidate).message).not.toHaveProperty('_pionNativeEntryId')
    }
    expect(d.state()).toHaveLength(1)
    expect(d.state()[0]).toMatchObject({ message: { _pionNativeEntryId: id } })
    const ordinary = fakeSdk('0'), normal = connectDisplay(ordinary, false)
    ordinary.accept(user())
    expect(normal.receipts).toEqual([])
    expect(normal.sdkEvents.every(e => !('_pionSdkUserAppendSource' in e))).toBe(true)
    expect(normal.state().map(e => e.type)).toEqual(['message_start', 'message_end'])
    normal.projection.record(start, h.scope, false)
    expect(normal.state()).toHaveLength(2)
  })
})
