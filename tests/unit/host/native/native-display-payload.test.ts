import { describe, expect, it } from 'vitest'
import { nativeDisplayPayload, projectHistoryRow, NATIVE_DISPLAY_FIELD_BYTES, NATIVE_DISPLAY_TEXT_BYTES,
  NATIVE_DISPLAY_METADATA_BYTES, NATIVE_DISPLAY_TRUNCATION, NATIVE_QUEUE_DISPLAY_TRUNCATION } from '../../../../src/host/native/conversation/display-payload'

const receipt = (fields: string[]) => ({ version: 1, displayOnly: true, truncated: true, fields })
const serializedBytes = (value: unknown) => Buffer.byteLength(JSON.stringify(value), 'utf8')
const message = <T>(content: T) => ({ role: 'user', content, timestamp: 1712345678901,
  _pionLiveMessageId: 'actual-live-id', _pionLiveEntryId: 'actual-entry-id',
  usage: { input: 500001, output: 2, totalTokens: 500003 } })

// Valid RGBA PNG exactly at the byte ceiling, using multiple nonempty IDAT
// chunks. The budget rechecks framing; codec validation has its own service tests.
function maximumPreview() {
  const chunk = (kind: string, data: Buffer) => {
    const out = Buffer.alloc(data.length + 12)
    out.writeUInt32BE(data.length); out.write(kind, 4); data.copy(out, 8)
    let crc = 0xffffffff
    for (const byte of out.subarray(4, -4)) {
      crc ^= byte
      for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0)
    }
    out.writeUInt32BE((crc ^ 0xffffffff) >>> 0, out.length - 4)
    return out
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(511); header.writeUInt32BE(43, 4); header[8] = 8; header[9] = 6
  // Deterministic zlib stored blocks over zero-filter RGBA scanlines.
  const rawLength = 43 * (1 + 511 * 4), compressed = Buffer.alloc(rawLength + 16)
  compressed[0] = 0x78; compressed[1] = 0x01
  let cursor = 2
  for (const [index, length] of [65535, rawLength - 65535].entries()) {
    compressed[cursor] = index; compressed.writeUInt16LE(length, cursor + 1)
    compressed.writeUInt16LE(length ^ 0xffff, cursor + 3); cursor += 5 + length
  }
  compressed.writeUInt32BE(((rawLength % 65521) * 65536 + 1) >>> 0, cursor)
  const count = 1 + (96 * 1024 - 57 - compressed.length) / 12
  const chunks = Array.from({ length: count }, (_, i) => chunk('IDAT', compressed.subarray(
    Math.floor(i * compressed.length / count), Math.floor((i + 1) * compressed.length / count))))
  const png = Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', header), ...chunks, chunk('IEND', Buffer.alloc(0))])
  expect(png.length).toBe(96 * 1024)
  return { kind: 'response', id: 1, ok: true, value: {
    target: { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 },
    id: 'attachment-00000000-0000-4000-8000-000000000001',
    thumbnail: { mimeType: 'image/png', width: 511, height: 43, data: png.toString('base64') }
  } }
}

describe('native display-only payload budget', () => {
  it('admits a maximum 96 KiB preview only through the independent successful-method argument', () => {
    const response = maximumPreview()
    expect(nativeDisplayPayload(response, 'attachments.preview')).toEqual(response)
    expect(serializedBytes(nativeDisplayPayload(response, 'attachments.preview'))).toBeLessThanOrEqual(896 * 1024)
    expect(() => nativeDisplayPayload(response)).toThrow('budget exceeded')
    expect(() => nativeDisplayPayload({ ...response, trustedPreview: true })).toThrow('budget exceeded')
    const event = { kind: 'event', sequence: 1, channel: 'attachments.preview', value: response.value }
    expect(() => nativeDisplayPayload(event)).toThrow('budget exceeded')
    expect(() => nativeDisplayPayload(event, 'attachments.preview')).toThrow('budget exceeded')
    expect(() => nativeDisplayPayload({ data: response.value.thumbnail.data })).toThrow('budget exceeded')
    expect(nativeDisplayPayload({ type: 'image', data: response.value.thumbnail.data })).toEqual({ type: 'image' })
  })

  it('rejects malformed trusted thumbnail shapes, dimensions, bytes and noncanonical base64', () => {
    const response = maximumPreview(), thumbnail = response.value.thumbnail
    for (const patch of [
      { width: 513 }, { height: 0 }, { width: 1.25 }, { width: 510 }, { mimeType: 'image/jpeg' },
      { data: thumbnail.data + 'AAAA' }, { data: thumbnail.data.slice(4) },
      { data: thumbnail.data + '\n' }, { data: thumbnail.data.slice(0, -4) },
      { data: 'not-png' }, { data: thumbnail.data, original: 'private' }
    ]) expect(() => nativeDisplayPayload({ ...response, value: { ...response.value,
      thumbnail: { ...thumbnail, ...patch } } }, 'attachments.preview')).toThrow()
    for (const invalid of [
      { ...response, ok: false }, { ...response, value: { ...response.value, data: thumbnail.data } },
      { ...response, value: { ...response.value, id: 'forged' } },
      { ...response, value: { ...response.value, target: { ...response.value.target, owner: true } } }
    ]) expect(() => nativeDisplayPayload(invalid, 'attachments.preview')).toThrow()
    // Small malformed data still receives full validation; no size-only permit.
    expect(() => nativeDisplayPayload({ ...response, value: { ...response.value,
      thumbnail: { ...thumbnail, data: 'AB==' } } }, 'attachments.preview')).toThrow()
  })
  it('clips a sent 2 MiB user reference without changing SDK/RunStore originals or identity', () => {
    const body = 'r'.repeat(2 * 1024 * 1024)
    const original = { kind: 'event', sequence: 81, channel: 'pion:agent-event', value: {
      type: 'message_start', _pionLive: { backendId: 'actual-backend', revision: 99 }, message: message(body)
    } }
    const before = JSON.stringify(original)
    const projected = nativeDisplayPayload(original) as typeof original
    expect(JSON.stringify(original)).toBe(before)
    expect(projected.value.message).toMatchObject({ ...message(body.slice(0, NATIVE_DISPLAY_FIELD_BYTES)),
      [NATIVE_DISPLAY_TRUNCATION]: receipt(['content']) })
    expect(projected.sequence).toBe(81)
    expect(projected.value._pionLive).toEqual(original.value._pionLive)
    expect(serializedBytes(projected)).toBeLessThan(1024 * 1024)
  })

  it('projects call identity without raw arguments and leaves SDK originals unchanged', () => {
    const call = { type: 'toolCall', id: 'actual-call', name: 'write', arguments: { secret: 'private-param' } }
    expect(nativeDisplayPayload(call)).toEqual({ type: 'toolCall', id: 'actual-call', name: 'write' })
    expect(call.arguments.secret).toBe('private-param')
    expect(nativeDisplayPayload({ type: 'tool_execution_start', toolCallId: 'actual-call', toolName: 'write',
      args: { secret: 'private-param' }, _pionLive: { backendId: 'actual-backend', revision: 1 } }))
      .toEqual({ type: 'tool_execution_start', toolCallId: 'actual-call', toolName: 'write',
        _pionLive: { backendId: 'actual-backend', revision: 1 } })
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
      partialResult: payload })).toEqual({ type: 'tool_execution_update', toolName: 'write', toolCallId: 'sdk-call',
      partialResult: { ...projected, content: [] } })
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
    const branchSummary = { type: 'branch_summary', ...slot, summary: 'private model context'.repeat(5000), fromId: 'private fork' }
    expect(nativeDisplayPayload(branchSummary)).toEqual({ type: 'branch_summary', ...slot })
    for (const original of [compaction, branchSummary]) {
      expect(projectHistoryRow(original).output).toEqual({ type: original.type, ...slot })
    }
    expect(nativeDisplayPayload({ type: 'compaction_end', reason: 'manual', aborted: false,
      result: { summary: 'private model context' }, errorMessage: 'private provider diagnostic' }))
      .toEqual({ type: 'compaction_end', reason: 'manual', aborted: false })
  })

  it('checks both file-tool labels and rejects oversized filtered output arrays', () => {
    expect(nativeDisplayPayload({ type: 'tool_execution_end', toolName: 'read', toolCallId: 'call',
      result: { toolName: 'write', content: [{ type: 'text', text: 'raw file output' }] } }))
      .toEqual({ type: 'tool_execution_end', toolName: 'read', toolCallId: 'call', result: { toolName: 'write', content: [] } })
    expect(() => nativeDisplayPayload({ role: 'toolResult', toolName: 'read',
      content: Array(16_001).fill({ type: 'image', data: 'opaque' }) })).toThrow('Native display payload budget exceeded')
  })

  it('preserves authoritative empty finals after clipping an earlier display frame', () => {
    nativeDisplayPayload({ type: 'message_start', message: message('x'.repeat(2 * 1024 * 1024)) })
    for (const content of ['', []]) {
      const final = { type: 'message_end', message: { ...message(content), role: 'assistant', stopReason: 'stop' } }
      expect(nativeDisplayPayload(final)).toEqual(final)
    }
  })

  it('preserves main per-field loss markers independently of local G1 clipping', () => {
    const mainFields = ['thinking', 'error', 'diff', 'outputText', 'subagentBatch']
    const input = { type: 'message_end', message: { ...message([
      { type: 'text', text: 'complete text' }, { type: 'thinking', thinking: 's'.repeat(2 * 1024 * 1024) }
    ]), role: 'assistant', _pionLiveTruncatedFields: mainFields } }
    const projected = nativeDisplayPayload(input) as typeof input
    expect(projected.message._pionLiveTruncatedFields).toEqual(mainFields)
    expect(projected.message.content[0]).toEqual({ type: 'text', text: 'complete text' })
    expect(projected.message.content[1]).toEqual({ type: '_pion_omitted' })
    expect(projected.message).not.toHaveProperty(NATIVE_DISPLAY_TRUNCATION)
    expect(projected.message._pionLiveMessageId).toBe(input.message._pionLiveMessageId)
    expect(input.message.content[1].thinking).toHaveLength(2 * 1024 * 1024)
    for (const content of ['', []]) {
      const final = { type: 'message_end', message: { ...message(content), role: 'assistant',
        stopReason: 'stop', _pionLiveTruncatedFields: ['error', 'diff', 'outputText', 'subagentBatch'] } }
      expect(nativeDisplayPayload(final)).toEqual(final)
    }
  })

  it('carries main loss markers through state and history without promoting them to G1 receipts', () => {
    const projectedMessage = { ...message('prefix'), role: 'assistant', _pionLiveTruncatedFields: ['text'] }
    for (const input of [
      { liveState: { events: [{ type: 'message_end', message: projectedMessage }] } },
      { page: { entries: [{ type: 'message', id: 'actual-entry-id', message: projectedMessage }] } }
    ]) expect(nativeDisplayPayload(input)).toEqual(input)
  })

  it('uses Unicode point boundaries and an aggregate UTF-8 budget', () => {
    const text = '😀汉é'.repeat(100000)
    const original = { content: [{ type: 'text', text }, { type: 'text', text }] }
    const projected = nativeDisplayPayload(original) as typeof original
    const [first, second] = projected.content
    const bytes = Buffer.byteLength(first.text!, 'utf8') + Buffer.byteLength(second.text!, 'utf8')
    expect(bytes).toBeLessThanOrEqual(NATIVE_DISPLAY_TEXT_BYTES)
    expect(first.text).toBe(Buffer.from(first.text!).toString('utf8'))
    expect(second.text).toBe(Buffer.from(second.text!).toString('utf8'))
    expect(text.startsWith(first.text!)).toBe(true)
    expect(first).toHaveProperty(NATIVE_DISPLAY_TRUNCATION, receipt(['text']))
    expect(second).toHaveProperty(NATIVE_DISPLAY_TRUNCATION, receipt(['text']))
  })

  it('bounds 32 large fields including quote/control/lone-surrogate JSON expansion', () => {
    for (const unit of ['"\\', '\u0000\u0001\n\t', '\ud800']) {
      const fields = Array.from({ length: 32 }, (_, index) => ({
        id: `actual-entry-${index}`, timestamp: index, text: unit.repeat(1024 * 1024)
      }))
      const original = { snapshot: { messages: fields } }
      const projected = nativeDisplayPayload(original) as typeof original
      expect(projected.snapshot.messages).toHaveLength(32)
      let total = 0
      for (let index = 0; index < 32; index++) {
        const row = projected.snapshot.messages[index]
        total += Buffer.byteLength(row.text, 'utf8')
        expect(row.id).toBe(fields[index].id)
        expect(row.timestamp).toBe(index)
        expect(row).toHaveProperty(NATIVE_DISPLAY_TRUNCATION, receipt(['text']))
      }
      expect(total).toBeLessThanOrEqual(NATIVE_DISPLAY_TEXT_BYTES)
      expect(serializedBytes(projected)).toBeLessThanOrEqual(NATIVE_DISPLAY_METADATA_BYTES + 6 * NATIVE_DISPLAY_TEXT_BYTES)
      expect(serializedBytes(projected)).toBeLessThan(1024 * 1024)
      expect(fields[31].text).toBe(unit.repeat(1024 * 1024))
    }
  })

  it('covers STATE snapshot messages, deltas, history parts and queue edit text locally', () => {
    const large = 's'.repeat(2 * 1024 * 1024)
    for (const input of [
      { liveState: { events: [{ type: 'message_start', message: message(large) }] } },
      { assistantMessageEvent: { type: 'text_delta', delta: large } },
      { entries: [{ id: 'sdk-entry', message: message([{ type: 'text', text: large }]) }] },
      { phase: 'edited', runId: 'actual-run', payload: { text: large, attachments: [] } },
      { result: { body: large } }
    ]) {
      const output = nativeDisplayPayload(input)
      expect(JSON.stringify(output)).toContain(NATIVE_DISPLAY_TRUNCATION)
      expect(serializedBytes(output)).toBeLessThan(1024 * 1024)
    }
  })

  it('summarizes scoped queue updates and snapshots without shifting run IDs when the display quota runs out', () => {
    const long = '😀'.repeat(200_000)
    const queue = {
      steering: [long, 's'], followUp: ['abcdefgh', long, ''], nativeFollowUpCount: 1,
      followUpRunIds: [null, 'run-1', 'run-2'],
      queueScope: { cwd: '/work', sessionPath: '/sdk/session.jsonl', backendId: 'backend', revision: 7 }
    }
    // 649 bytes left: 643 for the first summary, 1 for 's', and 5 for 'ab…'.
    const text = 'x'.repeat(NATIVE_DISPLAY_FIELD_BYTES)
    const delta = 'y'.repeat(NATIVE_DISPLAY_TEXT_BYTES - NATIVE_DISPLAY_FIELD_BYTES - 649)
    const event = { kind: 'event', value: { type: 'queue_update', ...queue } }
    const response = { kind: 'response', ok: true, value: { info: { queuedMessages: queue } } }
    const update = nativeDisplayPayload({ text, delta, ...event }) as typeof event
    const snapshot = nativeDisplayPayload({ text, delta, ...response }) as typeof response
    for (const projected of [update.value, snapshot.value.info.queuedMessages]) {
      expect(projected).toMatchObject({ ...queue, steering: ['😀'.repeat(160) + '…', 's'], followUp: ['ab…', '', ''] })
      expect(projected).toHaveProperty(NATIVE_QUEUE_DISPLAY_TRUNCATION, receipt(['steering', 'followUp']))
      expect(projected).not.toHaveProperty(NATIVE_DISPLAY_TRUNCATION)
    }
    expect(queue.steering).toEqual([long, 's'])
    expect(queue.followUp).toEqual(['abcdefgh', long, ''])

    const small = { ...queue, steering: ['s'], followUp: ['abcdefgh', '', ''] }
    expect(nativeDisplayPayload({ queuedMessages: small })).toEqual({ queuedMessages: small })
  })

  it('keeps queue identities, unrelated arrays, and structure under the fail-closed limits', () => {
    const large = 'x'.repeat(NATIVE_DISPLAY_METADATA_BYTES)
    for (const input of [
      { steering: [large], followUp: [] },
      { queuedMessages: { steering: [large] } },
      { queuedMessages: { steering: [], followUp: ['x'], followUpRunIds: [large] } },
      { type: 'queue_update', steering: [], followUp: new Array(16_000).fill('') },
      { queuedMessages: { steering: [], followUp: [], [NATIVE_QUEUE_DISPLAY_TRUNCATION]: receipt(['steering']) } }
    ]) expect(() => nativeDisplayPayload(input)).toThrow('Native display payload budget exceeded')
  })

  it('never strips references based on text patterns and keeps small finals unmodified', () => {
    const text = '<reference path="a">retain literally</reference>\n@file\n[reference]'
    const input = { type: 'message_end', message: { ...message(text), stopReason: 'stop' } }
    expect(nativeDisplayPayload(input)).toEqual(input)
  })

  it('removes opaque image payloads at every depth even after text exhaustion', () => {
    const original = { text: 'a'.repeat(2 * 1024 * 1024), nested: [{ type: 'image', mimeType: 'image/png',
      data: 'PRIVATE_IMAGE', arbitrary: { text: 'PRIVATE_NESTED_IMAGE' } }] }
    const output = nativeDisplayPayload(original) as typeof original
    expect(output.nested).toEqual([{ type: 'image', mimeType: 'image/png' }])
    expect(JSON.stringify(output)).not.toContain('PRIVATE_')
    expect(original.nested[0].data).toBe('PRIVATE_IMAGE')
  })

  it('fails closed for oversized identity/unknown strings, keys, arrays and tiny-field volume', () => {
    const large = 'x'.repeat(2 * 1024 * 1024)
    for (const input of [
      { id: large }, { token: large }, { unknown: large }, { [large]: 1 },
      Array.from({ length: 20000 }, () => ''), new Array(20000),
      Object.fromEntries(Array.from({ length: 20000 }, (_, i) => [`id${i}`, ''])),
      { [NATIVE_DISPLAY_TRUNCATION]: receipt(['id']) }
    ]) expect(() => nativeDisplayPayload(input)).toThrow('Native display payload budget exceeded')
    const tokens = { entryId: 'real', runId: 'real-run', token: 'real-token', text: '' }
    expect(nativeDisplayPayload(tokens)).toEqual(tokens)
  })
})
