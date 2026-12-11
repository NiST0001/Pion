import { describe, expect, it } from 'vitest'
import { assistantCostUsage, nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { NativeHistoryReader, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { IPC_EVENTS } from '../../../../src/shared/ipc'
import { LIVE_MAX_BYTES, LiveSessionProjection } from '../../../../src/main/agent/live-session-state'

const assistant = (total: unknown) => ({ role: 'assistant', content: [], usage: { cost: { total, input: 'private' }, private: 'secret' } })
const scope = { backendId: 'backend', revision: 1, cwd: '/work', sessionPath: '/sdk/session.jsonl' }
const frame = (message: unknown, type = 'message_end', parentToolCallId?: string) => ({ kind: 'event', sequence: 1,
  channel: IPC_EVENTS.AgentEvent, value: { type, message, _pionLive: scope, parentToolCallId } })

describe('native assistant cost display', () => {
  it('projects only finite nonnegative SDK totals, including actual zero', () => {
    for (const total of [0, 0.123456, Number.MAX_VALUE]) expect(assistantCostUsage(assistant(total))).toEqual({ cost: { total } })
    for (const total of [undefined, null, -1, NaN, Infinity, '1']) expect(assistantCostUsage(assistant(total))).toBeUndefined()
    for (const message of [{ ...assistant(1), role: 'user' }, { ...assistant(1), parentToolCallId: 'child' },
      { ...assistant(1), widgetKey: 'private' }]) expect(assistantCostUsage(message)).toBeUndefined()
  })

  it('keeps only owned root final usage on event and state lanes', () => {
    const message = { ...assistant(0), _pionLiveMessageId: 'backend:assistant:1' }
    const wire = nativeDisplayPayload(frame(message)) as any
    expect(wire.value.message.usage).toEqual({ cost: { total: 0 } })
    expect(JSON.stringify(wire)).not.toMatch(/secret|private/)
    for (const value of [frame(message, 'message_start'), frame(message, 'message_end', 'child'),
      frame({ ...message, _pionLiveMessageId: 'foreign:assistant:1' })]) {
      expect((nativeDisplayPayload(value) as any).value.message.usage).toBeUndefined()
    }
    const state = nativeDisplayPayload({ kind: 'response', ok: true, id: 1, value: {
      sessionFile: scope.sessionPath, liveState: { ...scope, events: [{ type: 'message_end', message }] }
    } }, 'session.state') as any
    expect(state.value.liveState.events[0].message.usage).toEqual({ cost: { total: 0 } })
  })

  it('keeps bounded live snapshot cost through the actual session.state display lane', () => {
    for (const total of [0, 0.125, Number.MAX_VALUE, -1, NaN, Infinity, '1', undefined]) {
      const projection = new LiveSessionProjection()
      const message = { ...assistant(total), timestamp: 1, content: [{ type: 'text', text: 'reply' }] }
      projection.record({ type: 'message_start', message })
      projection.record({ type: 'message_end', message })
      const liveState = projection.snapshot(scope.cwd, scope.sessionPath)
      const snapshot = nativeDisplayPayload({ kind: 'response', ok: true, id: 1,
        value: { sessionFile: scope.sessionPath, liveState } }, 'session.state') as any
      const final = snapshot.value.liveState.events.find((event: any) => event.type === 'message_end').message
      const expected = typeof total === 'number' && Number.isFinite(total) && total >= 0
        ? { cost: { total } } : undefined
      expect(final.usage).toEqual(expected)
      expect(final.content).toEqual([{ type: 'text', text: 'reply' }])
      expect(JSON.stringify(snapshot)).not.toMatch(/secret|private/)
      expect(Buffer.byteLength(JSON.stringify(liveState))).toBeLessThan(LIVE_MAX_BYTES)
      projection.record({ type: 'agent_start' })
      expect(projection.snapshot('/other', '/other.jsonl').events).toEqual([])
      expect(final.usage).toEqual(expected)
    }
  })

  it('retains costs of real history assistants even with private-only bodies', async () => {
    const target = { cwd: '/work', sessionPath: '/sdk/session.jsonl', sessionId: 'session', selectionRevision: 1 }
    const timestamp = '2026-01-01T00:00:00.000Z'
    const header = { type: 'session', version: 3, id: 'session', cwd: '/work', timestamp }
    const row = { type: 'message', id: 'assistant', parentId: null, timestamp,
      message: { ...assistant(0.25), content: [{ type: 'thinking', thinking: 'private reasoning' }] } }
    const snapshot = { sessionId: 'session', entries: [header, row], branch: [row], leafId: row.id,
      sourceRevision: 'source' } as unknown as NativeHistorySourceSnapshot
    const reader = new NativeHistoryReader('/unused', async () => snapshot)
    try {
      const page = await reader.page({ target, before: null, sourceRevision: null, limit: 200 }, () => {})
      const wire = nativeDisplayPayload({ kind: 'response', ok: true, id: 1, value: page }, 'session.history.page') as any
      expect(wire.value.page.entries[0].message.usage).toEqual({ cost: { total: 0.25 } })
      expect(JSON.stringify(wire)).not.toMatch(/secret|private reasoning/)
    } finally { await reader.shutdown() }
  })
})
