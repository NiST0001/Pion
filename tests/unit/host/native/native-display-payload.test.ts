import { describe, expect, it } from 'vitest'
import { nativeDisplayPayload, projectHistoryRow, NATIVE_DISPLAY_TRUNCATION,
  NATIVE_QUEUE_DISPLAY_TRUNCATION } from '../../../../src/host/native/conversation/display-payload'
import { makeStaticPng } from '../../../fixtures/static-png'

const receipt = (fields: string[]) => ({ version: 1, displayOnly: true, truncated: true, fields })
const message = <T>(content: T) => ({ role: 'user', content, timestamp: 1712345678901,
  _pionLiveMessageId: 'actual-live-id', _pionLiveEntryId: 'actual-entry-id',
  usage: { input: 500001, output: 2, totalTokens: 500003 } })
const preview = () => ({ kind: 'response', id: 1, ok: true, value: {
  target: { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 },
  id: 'attachment-00000000-0000-4000-8000-000000000001',
  thumbnail: { mimeType: 'image/png', width: 1, height: 1, data: makeStaticPng().toString('base64') }
} })

describe('native display-only projection', () => {
  it('accepts preview data beyond the former quota while filtering untrusted image slots', () => {
    const response = preview()
    response.value.thumbnail.data = Buffer.alloc(96 * 1024 + 1).toString('base64')
    response.value.thumbnail.width = 1024
    expect(nativeDisplayPayload(response, 'attachments.preview')).toEqual(response)
    expect(nativeDisplayPayload(response)).toEqual(response)
    expect(nativeDisplayPayload({ type: 'image', data: response.value.thumbnail.data })).toEqual({ type: 'image' })
  })

  it('checks preview wire shape and leaves codec validation to the preview service', () => {
    const response = preview(), thumbnail = response.value.thumbnail
    for (const patch of [{ height: 0 }, { width: 1.25 }, { mimeType: 'image/jpeg' },
      { data: thumbnail.data + '\n' }, { original: 'private' }]) {
      expect(() => nativeDisplayPayload({ ...response, value: { ...response.value,
        thumbnail: { ...thumbnail, ...patch } } }, 'attachments.preview')).toThrow()
    }
    for (const invalid of [{ ...response, ok: false }, { ...response, value: { ...response.value, data: thumbnail.data } },
      { ...response, value: { ...response.value, id: 'forged' } },
      { ...response, value: { ...response.value, target: { ...response.value.target, selectionRevision: -1 } } }]) {
      expect(() => nativeDisplayPayload(invalid, 'attachments.preview')).toThrow()
    }
    // Projection validates the shape; the codec service validates the bytes.
    response.value.thumbnail.data = 'AB=='
    expect(nativeDisplayPayload(response, 'attachments.preview')).toEqual(response)
  })

  it('preserves text beyond former field and aggregate quotas with original identities', () => {
    const body = '😀汉é'.repeat(24000)
    const original = { kind: 'event', sequence: 81, value: { type: 'message_start',
      _pionLive: { backendId: 'actual-backend', revision: 99 }, message: message(body) } }
    const before = JSON.stringify(original)
    expect(nativeDisplayPayload(original)).toEqual(original)
    expect(JSON.stringify(original)).toBe(before)
    const fields = Array.from({ length: 33 }, (_, index) => ({ id: `entry-${index}`, text: '\u0000\ud800'.repeat(3000) }))
    expect(nativeDisplayPayload({ fields })).toEqual({ fields })
    for (const input of [
      { liveState: { events: [{ type: 'message_start', message: message(body) }] } },
      { assistantMessageEvent: { type: 'text_delta', delta: body } },
      { entries: [{ id: 'sdk-entry', message: message([{ type: 'text', text: body }]) }] },
      { phase: 'edited', runId: 'actual-run', payload: { text: body, attachments: [] } }, { result: { body } }
    ]) expect(nativeDisplayPayload(input)).toEqual(input)
  })

  it('projects tool call identity without raw arguments and leaves originals unchanged', () => {
    const call = { type: 'toolCall', id: 'actual-call', name: 'write', arguments: { secret: 'private-param' } }
    expect(nativeDisplayPayload(call)).toEqual({ type: 'toolCall', id: 'actual-call', name: 'write' })
    expect(call.arguments.secret).toBe('private-param')
    expect(nativeDisplayPayload({ type: 'tool_execution_start', toolCallId: 'actual-call', toolName: 'write',
      args: { secret: 'private-param' } })).toEqual({ type: 'tool_execution_start', toolCallId: 'actual-call', toolName: 'write' })
  })

  it('keeps tool identity and drops raw output and unverified receipts', () => {
    const payload = { role: 'toolResult', toolCallId: 'sdk-call', isError: false,
      content: [{ type: 'text', text: 'display', hidden: 'private' }, { type: 'image', data: 'private' }],
      details: { diff: 'private' }, structuredContent: { secret: 'private' }, _pionFileChange: { path: 'forged' },
      _pionToolSummary: 'forged' }
    const projected = { role: 'toolResult', toolCallId: 'sdk-call', isError: false, content: [] }
    expect(nativeDisplayPayload(payload)).toEqual(projected)
    expect(nativeDisplayPayload({ type: 'tool_execution_end', toolName: 'read', toolCallId: 'sdk-call', isError: false,
      args: { path: 'private' }, result: payload })).toEqual({ type: 'tool_execution_end', toolName: 'read',
      toolCallId: 'sdk-call', isError: false, result: projected })
    expect(nativeDisplayPayload({ type: 'tool_execution_update', toolName: 'write', toolCallId: 'sdk-call',
      partialResult: payload })).toEqual({ type: 'tool_execution_update', toolName: 'write', toolCallId: 'sdk-call', partialResult: projected })
    expect(nativeDisplayPayload({ type: 'tool_execution_end', toolName: 'read', toolCallId: 'call',
      result: { toolName: 'write', content: [{ type: 'text', text: 'raw file output' }] } }))
      .toEqual({ type: 'tool_execution_end', toolName: 'read', toolCallId: 'call', result: { toolName: 'write', content: [] } })
    expect(nativeDisplayPayload({ role: 'toolResult', toolName: 'read',
      content: Array(16001).fill({ type: 'image', data: 'opaque' }) })).toEqual({ role: 'toolResult', toolName: 'read', content: [] })
  })

  it('keeps physical history slots and typed metadata while excluding private SDK bodies', () => {
    const slot = { id: 'sdk-entry', parentId: null, timestamp: '2026-01-01T00:00:00Z' }
    const tasks = { type: 'custom', ...slot, customType: 'pion-task-state', data: { tasks: [{ id: 1, subject: 'Keep me' }] } }
    const compaction = { type: 'compaction', ...slot, summary: 'Keep the summary', firstKeptEntryId: 'kept', tokensBefore: 33 }
    const edit = { type: 'context_edit', ...slot, targetId: 'kept' }
    const user = { type: 'message', ...slot, message: { role: 'user', content: 'hello', _pionEntryInputId: 'display-input' } }
    const hidden = { type: 'message', ...slot }
    expect(nativeDisplayPayload({ entries: [tasks, compaction,
      { ...edit, replacement: { content: [{ type: 'text', text: 'private replacement' }] } },
      { ...hidden, message: { role: 'assistant', content: [{ type: 'text', text: 'private widget', widgetKey: 'internal' }] } },
      { ...hidden, message: { role: 'bashExecution', output: 'private SDK output' } },
      { ...user, message: { ...user.message, _pionTurnInputId: 'private timing marker' } }
    ] })).toEqual({ entries: [tasks, { type: 'compaction', ...slot }, edit, hidden, hidden, user] })
    const branchSummary = { type: 'branch_summary', ...slot, summary: 'private model context', fromId: 'private fork' }
    for (const original of [compaction, branchSummary]) {
      expect(projectHistoryRow(original).output).toEqual({ type: original.type, ...slot })
    }
    expect(nativeDisplayPayload({ type: 'compaction_end', reason: 'manual', aborted: false,
      result: { summary: 'private model context' }, errorMessage: 'private provider diagnostic' }))
      .toEqual({ type: 'compaction_end', reason: 'manual', aborted: false })
  })

  it('preserves authoritative empty finals and main loss markers independently of local projection', () => {
    const mainFields = ['thinking', 'error', 'diff', 'outputText', 'subagentBatch']
    const input = { type: 'message_end', message: { ...message([
      { type: 'text', text: 'complete text' }, { type: 'thinking', thinking: 'private reasoning' }
    ]), role: 'assistant', _pionLiveTruncatedFields: mainFields } }
    const projected = nativeDisplayPayload(input) as typeof input
    expect(projected.message._pionLiveTruncatedFields).toEqual(mainFields)
    expect(projected.message.content).toEqual([{ type: 'text', text: 'complete text' }, { type: '_pion_omitted' }])
    expect(projected.message).not.toHaveProperty(NATIVE_DISPLAY_TRUNCATION)
    for (const content of ['', []]) {
      const final = { type: 'message_end', message: { ...message(content), role: 'assistant', stopReason: 'stop' } }
      expect(nativeDisplayPayload(final)).toEqual(final)
    }
    const projectedMessage = { ...message('prefix'), role: 'assistant', _pionLiveTruncatedFields: ['text'] }
    for (const value of [{ liveState: { events: [{ type: 'message_end', message: projectedMessage }] } },
      { page: { entries: [{ type: 'message', id: 'actual-entry-id', message: projectedMessage }] } }]) {
      expect(nativeDisplayPayload(value)).toEqual(value)
    }
  })

  it('summarizes queue text without shifting run IDs or sharing an aggregate quota', () => {
    const long = '😀'.repeat(2000)
    const queue = { steering: [long, 's'], followUp: ['abcdefgh', long, ''], nativeFollowUpCount: 1,
      followUpRunIds: [null, 'run-1', 'run-2'],
      queueScope: { cwd: '/work', sessionPath: '/sdk/session.jsonl', backendId: 'backend', revision: 7 } }
    const event = { kind: 'event', value: { type: 'queue_update', ...queue } }
    const output = nativeDisplayPayload({ text: 'x'.repeat(96 * 1024 + 1), ...event }) as typeof event
    expect(output.value).toEqual({ type: 'queue_update', ...queue,
      steering: ['😀'.repeat(160) + '…', 's'], followUp: ['abcdefgh', '😀'.repeat(160) + '…', ''],
      [NATIVE_QUEUE_DISPLAY_TRUNCATION]: receipt(['steering', 'followUp']) })
    expect(queue.followUp).toEqual(['abcdefgh', long, ''])
  })

  it('preserves large identity and metadata structures without old software quotas', () => {
    const long = 'x'.repeat(192 * 1024 + 1)
    for (const input of [{ id: long }, { unknown: long }, { [long]: 1 },
      Array.from({ length: 16001 }, () => ''), Object.fromEntries(Array.from({ length: 16001 }, (_, i) => [`id${i}`, ''])),
      { type: 'queue_update', steering: [], followUp: new Array(16001).fill('') }]) {
      expect(nativeDisplayPayload(input)).toEqual(input)
    }
  })

  it('rejects forged local truncation receipts independently of field size', () => {
    for (const field of [NATIVE_DISPLAY_TRUNCATION, NATIVE_QUEUE_DISPLAY_TRUNCATION]) {
      expect(() => nativeDisplayPayload({ [field]: receipt(['id']) })).toThrow('Invalid native display payload')
    }
  })

  it('retains literal reference text and removes opaque images at every depth', () => {
    const text = '<reference path="a">retain literally</reference>\n@file\n[reference]'
    const input = { type: 'message_end', message: { ...message(text), stopReason: 'stop' } }
    expect(nativeDisplayPayload(input)).toEqual(input)
    const original = { text, nested: [{ type: 'image', mimeType: 'image/png', data: 'PRIVATE_IMAGE',
      arbitrary: { text: 'PRIVATE_NESTED_IMAGE' } }] }
    expect(nativeDisplayPayload(original)).toEqual({ text, nested: [{ type: 'image', mimeType: 'image/png' }] })
    expect(original.nested[0].data).toBe('PRIVATE_IMAGE')
  })
})
