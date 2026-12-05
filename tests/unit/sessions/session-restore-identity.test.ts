import { describe, expect, it } from 'vitest'
import { LIVE_MAX_BYTES, LiveSessionProjection } from '../../../src/main/agent/live-session-state'
import type { SessionInfo, WireEntry, WireEvent, WireEventInput, WireMessage } from '../../../src/shared/types'

const T = 1_780_000_000_000
const owner = { cwd: '/fixture/project', sessionPath: '/fixture/sessions/current.jsonl', sessionId: 'fixture-current' }
type Owner = typeof owner
type MessageEvent = Extract<WireEvent, { type: 'message_start' | 'message_end' }>

function jsonClone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T
}

function asWireEventInput(event: WireEvent): WireEventInput {
  return event
}

function messageOf(event: WireEventInput): WireMessage {
  if (event.type !== 'message_start' && event.type !== 'message_end') throw new Error('Expected message lifecycle event')
  return (event as MessageEvent).message
}

// SDK 1.0.4 appends ordinary messages after message_end, without entry_appended.
// The fake manager supplies the real disk IDs; only RPC display messages are annotated.
class FixtureManager {
  readonly entries: WireEntry[] = []

  appendMessage(id: string, rawMessage: WireMessage): WireEntry {
    if (typeof rawMessage.timestamp !== 'number') throw new Error('Fixture needs an SDK message clock')
    if ('_pionLiveMessageId' in rawMessage || '_pionLiveEntryId' in rawMessage) throw new Error('Do not persist RPC annotations')
    const entry: WireEntry = { type: 'message', id, parentId: this.entries.at(-1)?.id ?? null,
      timestamp: new Date(rawMessage.timestamp + 27).toISOString(), message: jsonClone(rawMessage) }
    this.entries.push(entry)
    return entry
  }

  getEntries(): WireEntry[] {
    return jsonClone(this.entries)
  }
}

class RpcFixture {
  readonly projection = new LiveSessionProjection()
  readonly manager = new FixtureManager()
  readonly parsed: WireEventInput[] = []
  readonly forwarded: WireEventInput[] = []
  isStreaming = false

  constructor(readonly selection: Owner = owner) {}

  emit(event: WireEvent): WireEventInput {
    // Each RPC line is parsed separately: start/end never share an SDK object.
    const parsed = jsonClone(asWireEventInput(event))
    this.parsed.push(parsed)
    this.projection.record(parsed)
    if (parsed.type === 'agent_start') this.isStreaming = true
    if (parsed.type === 'agent_settled') this.isStreaming = false
    const forwarded = jsonClone({ ...this.projection.annotateEvent(parsed),
      _pionLive: this.projection.metadata(this.selection.cwd, this.selection.sessionPath) })
    this.forwarded.push(forwarded)
    return forwarded
  }

  session(): SessionInfo {
    return jsonClone({ sessionId: this.selection.sessionId, sessionFile: this.selection.sessionPath,
      isStreaming: this.isStreaming, isCompacting: false,
      messageCount: this.manager.entries.filter((entry) => entry.type === 'message').length,
      pendingMessageCount: 0, liveState: this.projection.snapshot(this.selection.cwd, this.selection.sessionPath) })
  }
}

function beginTurn(fixture: RpcFixture, id = 'first', clock = T, prompt = '安装这个吧', reply = '已经处理好了。') {
  const user: WireMessage = { role: 'user', timestamp: clock, content: [{ type: 'text', text: prompt }] }
  const assistant: WireMessage = { role: 'assistant', timestamp: clock + 1_000,
    content: [{ type: 'text', text: reply }], stopReason: 'stop' }
  const eventOffset = fixture.forwarded.length
  fixture.emit({ type: 'agent_start' })
  const userStart = fixture.emit({ type: 'message_start', message: user })
  const userEnd = fixture.emit({ type: 'message_end', message: user })
  const userEntry = fixture.manager.appendMessage(`${id}-user`, user)
  const assistantStart = fixture.emit({ type: 'message_start', message: { ...assistant, content: [] } })
  const draft = `准备回复：${reply}`
  fixture.emit({ type: 'message_update', usage: null, assistantMessageEvent: { type: 'text_delta', delta: draft } })
  return { user, assistant, userStart, userEnd, userEntry, assistantStart, draft, eventOffset, id }
}

function finishTurn(fixture: RpcFixture, turn: ReturnType<typeof beginTurn>) {
  const assistantEnd = fixture.emit({ type: 'message_end', message: turn.assistant })
  const assistantEntry = fixture.manager.appendMessage(`${turn.id}-assistant`, turn.assistant)
  fixture.emit({ type: 'agent_end', messages: [turn.user, turn.assistant], willRetry: false })
  fixture.emit({ type: 'agent_settled' })
  return { ...turn, assistantEnd, assistantEntry }
}

function completedFixture(selection: Owner = owner) {
  const fixture = new RpcFixture(selection)
  return { fixture, turn: finishTurn(fixture, beginTurn(fixture)) }
}

describe('session restore identity across real RPC-shaped messages', () => {
  it('keeps parsed lifecycle objects and unannotated manager entries separate, with independent clocks', () => {
    const { fixture, turn } = completedFixture()
    const lifecycle = fixture.parsed.filter((event) => event.type === 'message_start' || event.type === 'message_end')
    expect(fixture.parsed.some((event) => event.type === 'entry_appended')).toBe(false)
    expect(lifecycle).toHaveLength(4)
    expect(messageOf(lifecycle[0])).not.toBe(messageOf(lifecycle[1]))
    expect(messageOf(lifecycle[2])).not.toBe(messageOf(lifecycle[3]))
    const forwarded = fixture.forwarded.filter((event) => event.type === 'message_start' || event.type === 'message_end')
    expect(forwarded.map((event) => messageOf(event)._pionLiveMessageId)).toEqual([
      `${fixture.projection.backendId}:1`, `${fixture.projection.backendId}:1`,
      `${fixture.projection.backendId}:2`, `${fixture.projection.backendId}:2`
    ])
    for (const event of lifecycle) expect(messageOf(event)).not.toHaveProperty('_pionLiveMessageId')
    for (const event of forwarded) expect(messageOf(event)).not.toHaveProperty('_pionLiveEntryId')
    expect(fixture.session()).toMatchObject({ isStreaming: false, messageCount: 2 })
    expect(fixture.session().liveState?.events.some((event) => event.type === 'entry_appended')).toBe(false)
    expect(fixture.manager.getEntries()).toEqual([turn.userEntry, turn.assistantEntry])
    for (const entry of fixture.manager.getEntries()) {
      expect(entry.message).not.toHaveProperty('_pionLiveMessageId')
      expect(entry.message).not.toHaveProperty('_pionLiveEntryId')
      expect(Date.parse(entry.timestamp)).toBe(Number(entry.message?.timestamp) + 27)
    }
  })

  it('marks only clipped fields on the bounded live assistant', () => {
    const fixture = new RpcFixture()
    const huge = 'x'.repeat(LIVE_MAX_BYTES)
    fixture.emit({ type: 'agent_start' })
    fixture.emit({ type: 'message_start', message: { role: 'assistant', timestamp: T, content: [] } })
    fixture.emit({ type: 'message_update', usage: null, assistantMessageEvent: { type: 'text_delta', delta: 'partial prefix' } })
    fixture.emit({ type: 'message_update', usage: null, assistantMessageEvent: { type: 'thinking_delta', delta: 'complete reasoning' } })
    fixture.emit({ type: 'message_update', usage: null, assistantMessageEvent: { type: 'text_delta', delta: huge } })
    const before = fixture.session().liveState!
    const partial = messageOf(before.events[0])
    expect(partial._pionLiveTruncatedFields).toEqual(['text'])
    expect(before.events.slice(1)).toEqual([
      { type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: 'partial prefix' } },
      { type: 'message_update', assistantMessageEvent: { type: 'thinking_delta', delta: 'complete reasoning' } }
    ])

    fixture.emit({ type: 'message_end', message: { role: 'assistant', timestamp: T,
      content: [{ type: 'text', text: `partial prefix final ${huge}` }, { type: 'thinking', thinking: huge }], stopReason: 'stop' } })
    const after = fixture.session().liveState!
    const final = messageOf(after.events.find(event => event.type === 'message_end')!)
    expect(after.revision).toBeGreaterThan(before.revision)
    expect(final._pionLiveMessageId).toBe(partial._pionLiveMessageId)
    expect(final._pionLiveTruncatedFields).toEqual(['text', 'thinking'])
    expect(Buffer.byteLength(JSON.stringify(after))).toBeLessThanOrEqual(LIVE_MAX_BYTES)
  })
})
