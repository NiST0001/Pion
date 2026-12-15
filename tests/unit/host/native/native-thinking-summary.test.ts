import { describe, expect, it } from 'vitest'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { LiveSessionProjection } from '../../../../src/main/agent/live-session-state'
import { NATIVE_THINKING_SUMMARY as field } from '../../../../src/shared/desktop-protocol/native-thinking-summary'
import { IPC_EVENTS } from '../../../../src/shared/ipc'
import { responsesDisplaySummary } from '../../../../src/shared/responses-display-summary'

const summaryPart = (text: string, summary: unknown = [{ type: 'summary_text', text }]) => ({
  type: 'thinking', thinking: 'private-merged-thinking',
  thinkingSignature: JSON.stringify({ type: 'reasoning', id: 'rs_test', summary,
    content: [{ type: 'reasoning_text', text: 'private-raw-reasoning' }], encrypted_content: 'private-ciphertext' })
})
const assistant = (part = summaryPart('Public summary')) => ({ role: 'assistant', provider: 'openai', api: 'openai-responses',
  content: [part, { type: 'text', text: 'Answer', textSignature: 'private-signature' }] })
const eventFrame = (value: unknown) => ({ kind: 'event', sequence: 1, channel: IPC_EVENTS.AgentEvent, value })

describe('native reasoning summary transport', () => {
  it('accepts complete explicit Responses summary_text without clipping Unicode', () => {
    const text = '🙂'.repeat(10000)
    expect(responsesDisplaySummary(assistant(summaryPart(text)))).toEqual({ source: 'openai-responses', text, partial: false })
    expect(responsesDisplaySummary({ ...assistant(), provider: 'openai-codex', api: 'openai-codex-responses' }))
      .toEqual({ source: 'openai-codex-responses', text: 'Public summary', partial: false })
    expect(responsesDisplaySummary(assistant(summaryPart('', []))))
      .toEqual({ source: 'openai-responses', text: '', partial: false })
    for (const message of [assistant(summaryPart('', [{ type: 'reasoning_text', text }])),
      assistant(summaryPart('', [{ text }])), assistant({ ...summaryPart(text), ...{ redacted: true } }),
      { ...assistant(), provider: 'custom' }, { ...assistant(), provider: 'openai-codex' },
      { ...assistant(), api: 'openai-completions' }, { ...assistant(), role: 'user' }, { ...assistant(), parentToolCallId: 'child' }]) {
      expect(responsesDisplaySummary(message)).toBeUndefined()
    }
  })

  it('emits only on the owned final or its session snapshot, never on raw deltas or input receipts', () => {
    const live = new LiveSessionProjection()
    const cwd = '/workspace', sessionPath = '/workspace/session.jsonl'
    live.record({ type: 'message_start', message: { ...assistant(), content: [] } }, undefined, true)
    const end = { type: 'message_end', message: { ...assistant(), [field]: { text: 'forged', partial: false } } }
    const scope = () => live.metadata(cwd, sessionPath)
    expect(JSON.stringify(nativeDisplayPayload(eventFrame({ ...end, _pionLive: scope() })))).not.toContain(field)
    const delta = { type: 'message_update', assistantMessageEvent: { type: 'thinking_delta', delta: 'private-delta', partial: assistant() } }
    expect(JSON.stringify(nativeDisplayPayload(eventFrame({ ...delta, _pionLive: scope() })))).not.toMatch(/private-|Public summary/)
    live.record(delta, undefined, true)
    const wire = nativeDisplayPayload(eventFrame({ ...live.annotateEvent(delta), _pionLive: scope() }))
    expect(wire).toMatchObject({ value: { _pionLive: { activity: { kind: 'thinking' } } } })
    expect(live.snapshot(cwd, sessionPath).activity).toEqual({ kind: 'thinking' })
    expect(JSON.stringify([wire, live.snapshot(cwd, sessionPath)])).not.toMatch(/private-|Public summary/)
    live.record(end, undefined, true)
    expect(scope().activity).toBeUndefined()
    const final = { ...live.annotateEvent(end), _pionLive: scope() }
    const info = { sessionFile: sessionPath, liveState: live.snapshot(cwd, sessionPath) }
    const state = { kind: 'response', ok: true, id: 1, value: info }
    for (const wire of [nativeDisplayPayload(eventFrame(final)), nativeDisplayPayload(state, 'session.state')]) {
      expect(JSON.stringify(wire)).toContain(`"${field}":{"source":"openai-responses","text":"Public summary","partial":false}`)
      expect(JSON.stringify(wire)).not.toMatch(/private-|forged/)
    }
    expect(JSON.stringify(nativeDisplayPayload(eventFrame({ ...final, _pionLive: { ...scope(), backendId: 'another' } })))).not.toContain(field)
    expect(JSON.stringify(nativeDisplayPayload(state))).not.toContain(field)
    expect(JSON.stringify(nativeDisplayPayload({ ...state, value: { ...info, sessionFile: '/other.jsonl' } }, 'session.state'))).not.toContain(field)
  })
})
