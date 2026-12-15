import { afterEach, describe, expect, it, vi } from 'vitest'
import { NATIVE_USER_APPEND_ENV } from '../../../src/host/native/conversation/history-live-evidence'
import type { AgentSession, AgentSessionEvent, ExtensionAPI, ExtensionContext, SessionEntry } from '@earendil-works/pi-coding-agent'
import { createMessageIdentities } from '../../../src/main/agent/message-identities'
import { createConversationTiming } from '../../../src/main/agent/conversation-timing'
import { getDisplaySource } from '../../../src/main/agent/message-display-source'
import { parseMessageIdentity, PION_MESSAGE_IDENTITY_TYPE } from '../../../src/shared/message-identities'

const record = { version: 1, runtimeId: 'runtime', inputId: 'runtime:message:1', entryId: 'sdk-0', role: 'assistant',
  cwd: '/project', sessionId: 'session', sessionPath: '/sessions/session.jsonl' }
afterEach(() => vi.unstubAllEnvs())

function harness(withTiming: boolean | 'inside' = false, native = false) {
  vi.stubEnv(NATIVE_USER_APPEND_ENV, native ? '1' : '0')
  const branch: SessionEntry[] = []
  let sessionId = 'session', sessionPath = '/sessions/session.jsonl', cwd = '/project'
  const appendMessage = vi.fn(function (this: unknown, message: unknown) {
    const id = `sdk-${branch.length}`
    branch.push({ type: 'message', id, message, parentId: null, timestamp: 'entry-clock' } as SessionEntry)
    return id
  })
  const manager = { appendMessage, getEntry: (id: string) => branch.find(entry => entry.id === id),
    getBranch: vi.fn(() => branch), getLeafId: () => branch.at(-1)?.id ?? null, getSessionId: () => sessionId, getSessionFile: () => sessionPath, getCwd: () => cwd }
  const ctx = { sessionManager: manager } as unknown as ExtensionContext
  const handlers = new Map<string, (event: any, ctx: ExtensionContext) => unknown>()
  const listeners = new Set<(event: AgentSessionEvent) => void>()
  const deliver = (event: unknown) => { for (const listener of listeners) listener(event as AgentSessionEvent) }
  const unsubscribe = vi.fn(function (this: unknown) { listeners.clear() })
  const subscribe = vi.fn(function (this: unknown, listener: (event: AgentSessionEvent) => void) { listeners.add(listener); return unsubscribe })
  const dispose = vi.fn(function (this: unknown) { listeners.clear() })
  const session = { sessionManager: manager, subscribe, dispose } as unknown as AgentSession
  const append = vi.fn((customType: string, data: unknown) => {
    const entry = { type: 'custom', customType, data, id: `custom-${branch.length}`, parentId: null, timestamp: '' } as SessionEntry
    branch.push(entry)
    deliver({ type: 'entry_appended', entry })
  })
  const helper = createMessageIdentities('runtime')
  const api = { on: (name: string, handler: any) => {
    const previous = handlers.get(name)
    handlers.set(name, (event: any, context: ExtensionContext) => { previous?.(event, context); return handler(event, context) })
  }, appendEntry: append } as unknown as ExtensionAPI
  const timing = withTiming ? createConversationTiming('runtime') : undefined
  if (withTiming === 'inside') { timing!.extension(api); timing!.attach(session) }
  helper.extension(api)
  helper.attach(session)
  if (withTiming === true) { timing!.extension(api); timing!.attach(session) }
  const fire = (type: string, message?: unknown) => handlers.get(type)?.({ type, message }, ctx)
  const event = (type: string, message: unknown) => { fire(type, message); deliver({ type, message }) }
  const persist = (message: unknown) => manager.appendMessage(message as Parameters<typeof manager.appendMessage>[0])
  return { branch, manager, ctx, session, append, appendMessage, subscribe, unsubscribe, dispose, helper, fire, event, persist,
    switchSource: (kind: string) => { if (kind === 'id') sessionId = 'other'; if (kind === 'path') sessionPath = '/other'; if (kind === 'cwd') cwd = '/other' } }
}
const message = (role = 'assistant') => Object.freeze({ role, content: 'identical content', timestamp: 7 })

describe('message identity exact display schema', () => {
  it('accepts only the exact fields and preserves complete identities', () => {
    expect(parseMessageIdentity(record)).toEqual(record)
    expect(parseMessageIdentity({ ...record, text: 'secret' })).toBeUndefined()
    expect(parseMessageIdentity({ ...record, version: 2 })).toBeUndefined()
    expect(parseMessageIdentity({ ...record, role: 'system' })).toBeUndefined()
    for (const key of Object.keys(record)) {
      const missing = { ...record } as Record<string, unknown>; delete missing[key]
      expect(parseMessageIdentity(missing)).toBeUndefined()
    }
    for (const key of ['runtimeId', 'inputId', 'entryId', 'sessionId', 'cwd', 'sessionPath']) {
      const long = { ...record, [key]: 'x'.repeat(key === 'cwd' || key === 'sessionPath' ? 32769 : 513) }
      expect(parseMessageIdentity(long)).toEqual(long)
      for (const value of ['', null, 1, 'a\0b']) {
        expect(parseMessageIdentity({ ...record, [key]: value })).toBeUndefined()
      }
    }
    for (const value of [null, [], true]) expect(parseMessageIdentity(value)).toBeUndefined()
    expect(parseMessageIdentity({ ...record, [Symbol('extra')]: 1 })).toBeUndefined()
  })
})

describe('actual SDK append identity receipts', () => {
  it.each(['user', 'assistant', 'toolResult'])('clones %s events before append, preserving actual objects and clocks', role => {
    const h = harness(), source = message(role), events: AgentSessionEvent[] = []
    h.session.subscribe(event => events.push(event))
    h.event('message_start', source)
    h.event('message_end', source) // SDK ordinary message_end precedes appendMessage.
    expect(h.append).not.toHaveBeenCalled()
    h.persist(source)
    expect(h.append).not.toHaveBeenCalled()
    h.fire('agent_settled')
    expect(h.append).toHaveBeenCalledExactlyOnceWith(PION_MESSAGE_IDENTITY_TYPE, { ...record, role })
    for (const event of events.slice(0, 2)) {
      expect(event).toMatchObject({ message: { ...source, _pionEntryInputId: 'runtime:message:1' } })
      expect((event as any).message).not.toBe(source)
    }
    expect(source).toEqual({ role, content: 'identical content', timestamp: 7 })
    expect((h.branch[0] as any).message).toBe(source)
    expect(events.map(event => event.type)).toEqual(['message_start', 'message_end', 'entry_appended'])
    h.fire('agent_settled')
    expect(h.append).toHaveBeenCalledTimes(1)
    expect(h.appendMessage.mock.contexts[0]).toBe(h.manager)
    expect(h.subscribe.mock.contexts[0]).toBe(h.session)
  })

  it('forwards each native final once and only binds the exact persisted object', async () => {
    const h = harness(true, true), events: AgentSessionEvent[] = []
    h.session.subscribe(event => events.push(event))
    const first = message(), next = message()
    h.event('message_end', first)
    h.persist({ ...first }) // Same text and clock on a different object.
    h.event('message_start', next)
    h.event('message_end', next)
    h.persist(next)
    h.event('tool_execution_start', {})
    await Promise.resolve()
    expect(events.map(event => event.type)).toEqual(['message_end', 'message_start', 'message_end', 'tool_execution_start'])
    expect(events[0]).not.toHaveProperty('_pionSdkAssistantAppend')
    expect(events[2]).toMatchObject({ _pionSdkAssistantAppend: { entryId: 'sdk-1', role: 'assistant' } })
    expect(h.append).not.toHaveBeenCalled()
  })

  it('mints narrow tool DTOs only after actual append identity revalidation, once per original notice', () => {
    const h = harness(), events: any[] = []
    h.session.subscribe(event => events.push(event))
    const assistant = { role: 'assistant', content: [{ type: 'toolCall', id: 'call-sdk', name: 'write', arguments: { secret: true } }] }
    const result = { role: 'toolResult', toolCallId: 'call-sdk', isError: true,
      content: [{ type: 'text', text: 'original error' }, { type: 'image', data: 'private-bytes' }], usage: { total: 1 } }
    h.event('message_end', assistant); h.event('message_end', result)
    expect(events.every(event => !event._pionSdkToolEntry)).toBe(true)
    h.persist(assistant); h.persist(result); h.fire('agent_settled')
    const receipts = events.filter(event => event._pionSdkToolEntry).map(event => event._pionSdkToolEntry)
    expect(receipts).toEqual([
      { id: 'sdk-0', message: { role: 'assistant', content: [{ type: 'toolCall', id: 'call-sdk', name: 'write' }] } },
      { id: 'sdk-1', message: { role: 'toolResult', toolCallId: 'call-sdk', isError: true, content: [{ type: 'text', text: 'original error' }] } }
    ])
    expect(JSON.stringify(receipts)).not.toMatch(/arguments|secret|private-bytes|usage/)
    expect(result.usage.total).toBe(1)
    h.fire('agent_settled')
    expect(events.filter(event => event._pionSdkToolEntry)).toHaveLength(2)
  })

  it('preserves the earliest tool receipt in a large turn and retires it after delivery', () => {
    const h = harness(), ids: string[] = []
    h.session.subscribe(event => {
      const tool = (event as { _pionSdkToolEntry?: { id: string } })._pionSdkToolEntry
      if (tool) ids.push(tool.id)
    })
    h.persist({ role: 'toolResult', toolCallId: 'early', content: 'result' })
    for (let i = 0; i < 2048; i++) h.persist(message('user'))
    h.fire('agent_settled')
    expect(ids).toEqual(['sdk-0'])
    h.append(...h.append.mock.calls[0])
    expect(ids).toEqual(['sdk-0'])
  })

  it('gives equal-text/equal-clock objects distinct identities without a synthetic event', () => {
    const h = harness()
    h.persist(message()); h.persist(message())
    h.fire('agent_settled')
    expect(h.append.mock.calls.map(([, data]) => data)).toEqual([record,
      { ...record, inputId: 'runtime:message:2', entryId: 'sdk-1' }])
  })

  it('rejects thrown appends even after the SDK tree was mutated', () => {
    const h = harness(), source = message(), original = h.appendMessage.getMockImplementation()!
    h.appendMessage.mockImplementationOnce(function (this: unknown, value) { original.call(this, value); throw new Error('persist failed') })
    expect(() => h.persist(source)).toThrow('persist failed')
    h.fire('agent_settled'); h.fire('agent_settled')
    expect(h.append).not.toHaveBeenCalled()
  })

  it.each(['id', 'object', 'entry', 'replacement', 'missing'])('retires conflicting %s evidence', kind => {
    const h = harness(), source = message()
    h.persist(source)
    const entry = h.branch[0] as Extract<SessionEntry, { type: 'message' }>
    if (kind === 'id') h.branch.push({ ...entry, message: message() } as SessionEntry)
    if (kind === 'object') h.branch.push({ ...entry, id: 'duplicate-object' })
    if (kind === 'entry') h.branch.push(entry)
    if (kind === 'replacement') entry.message = { ...entry.message }
    if (kind === 'missing') h.manager.getBranch.mockReturnValue([])
    h.fire('agent_settled')
    expect(h.append).not.toHaveBeenCalled()
  })

  it('rejects a false getEntry object and duplicate object append', () => {
    const h = harness(), source = message()
    h.persist(source); h.persist(source); h.fire('agent_settled')
    expect(h.append).not.toHaveBeenCalled()
    const other = harness()
    vi.spyOn(other.manager, 'getEntry').mockImplementation(id => ({ ...other.branch.find(entry => entry.id === id)! }))
    other.persist(message()); other.fire('agent_settled')
    expect(other.append).not.toHaveBeenCalled()
  })

  it.each(['id', 'path', 'cwd', 'manager', 'generation', 'shutdown'])('rejects changed %s ownership', kind => {
    const h = harness()
    h.persist(message())
    if (kind === 'manager') h.ctx.sessionManager = { ...h.manager } as unknown as ExtensionContext['sessionManager']
    else if (kind === 'generation') h.fire('session_start')
    else if (kind === 'shutdown') h.fire('session_shutdown')
    else h.switchSource(kind)
    h.fire('agent_settled')
    expect(h.append).not.toHaveBeenCalled()
  })

  it('checks navigation and duplicate evidence after each custom append even with an unchanged leaf', () => {
    const h = harness()
    h.persist(message()); h.persist(message())
    h.session.subscribe(event => { if (event.type === 'entry_appended') h.branch.push(h.branch[1]) })
    h.fire('agent_settled')
    expect(h.append).toHaveBeenCalledTimes(1)
  })

  it('consumes thrown custom appends without retrying or exposing bookkeeping errors', () => {
    const h = harness()
    h.persist(message())
    h.append.mockImplementationOnce(() => { throw new Error('custom failed') })
    expect(() => h.fire('agent_settled')).not.toThrow()
    h.fire('agent_settled')
    expect(h.append).toHaveBeenCalledTimes(1)
  })

  it.each([true, 'inside'] as const)('composes with timing order %s and restores both wrappers on reverse disposal', order => {
    const h = harness(order), source = message('user'), events: AgentSessionEvent[] = []
    h.session.subscribe(event => events.push(event))
    h.event('message_start', source); h.event('message_end', source); h.persist(source)
    h.fire('agent_settled')
    expect(events[0]).toMatchObject({ message: { _pionEntryInputId: 'runtime:message:1', _pionTurnInputId: 'runtime:1' } })
    expect(h.append.mock.calls.map(([kind]) => kind)).toEqual(order === true
      ? [PION_MESSAGE_IDENTITY_TYPE, 'pion-turn-timing'] : ['pion-turn-timing', PION_MESSAGE_IDENTITY_TYPE])
    expect(h.append.mock.calls.find(([kind]) => kind === 'pion-turn-timing')?.[1])
      .toMatchObject({ userEntryId: 'sdk-0', inputId: 'runtime:1', startedAt: 7 })
    expect(getDisplaySource((events[0] as any).message)).toBe(source)
    expect(h.appendMessage.mock.calls[0][0]).toBe(source)
    expect(h.appendMessage.mock.contexts[0]).toBe(h.manager)
    expect(h.subscribe.mock.contexts[0]).toBe(h.session)
    expect(source).not.toHaveProperty('_pionEntryInputId')
    expect(source).not.toHaveProperty('_pionTurnInputId')
    h.session.dispose()
    expect(h.session.subscribe).toBe(h.subscribe)
    expect(h.manager.appendMessage).toBe(h.appendMessage)
    expect(h.session.dispose).toBe(h.dispose)
    expect(h.dispose).toHaveBeenCalledTimes(1)
  })

  it('ignores SDK clone fields as display source evidence and keeps actual append identity', () => {
    const h = harness(true), source = message('user'), events: AgentSessionEvent[] = []
    h.session.subscribe(event => events.push(event))
    h.event('message_start', source)
    const display = (events[0] as any).message
    const sdkClone = Object.freeze({ ...display, source, _pionDisplaySource: source, displaySource: source })
    expect(getDisplaySource(sdkClone)).toBe(sdkClone)
    h.event('message_end', sdkClone)
    expect((events[1] as any).message._pionEntryInputId).toBe('runtime:message:2')
    // A copied turn token remains an untrusted field; only the original object has a timing receipt.
    h.persist(sdkClone)
    h.fire('agent_settled')
    expect(h.append.mock.calls.map(([kind]) => kind)).toEqual([PION_MESSAGE_IDENTITY_TYPE])
    expect(h.append.mock.calls[0][1]).toMatchObject({ inputId: 'runtime:message:2', entryId: 'sdk-0' })
    expect(h.appendMessage.mock.calls[0][0]).toBe(sdkClone)
    expect((h.branch[0] as any).message).toBe(sdkClone)
    expect(getDisplaySource(display)).toBe(source)
  })

  it('preserves unsubscribe/dispose receivers, restores wrappers, and blocks leaked callbacks', () => {
    const h = harness(), listener = vi.fn(), receiver = {}
    const stop = h.session.subscribe(listener)
    stop.call(receiver); stop.call(receiver)
    expect(h.unsubscribe).toHaveBeenCalledTimes(1)
    expect(h.unsubscribe.mock.contexts[0]).toBe(receiver)
    h.helper.attach(h.session)
    h.session.subscribe(listener)
    h.persist(message())
    const wrappedDispose = h.session.dispose
    wrappedDispose.call(h.session); wrappedDispose.call(h.session)
    expect(h.dispose).toHaveBeenCalledTimes(1)
    expect(h.dispose.mock.contexts[0]).toBe(h.session)
    expect(h.session.dispose).toBe(h.dispose)
    expect(h.session.subscribe).toBe(h.subscribe)
    expect(h.manager.appendMessage).toBe(h.appendMessage)
    h.event('message_start', message()); h.fire('agent_settled')
    expect(listener).not.toHaveBeenCalled()
    expect(h.append).not.toHaveBeenCalled()
  })
})
