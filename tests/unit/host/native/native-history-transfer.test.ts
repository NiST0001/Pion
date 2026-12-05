import { afterEach, describe, expect, it, vi } from 'vitest'
import { NativeHistoryReader, NATIVE_HISTORY_RESPONSE_BYTES, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { resolveHistoryTools, type HistoryToolLink } from '../../../../src/host/native/conversation/history-file-changes'
import { historyPublications, historyTransferFingerprints } from '../../../../src/host/native/conversation/history-transfer'
import * as toolProjection from '../../../../src/host/native/conversation/tool-summary'
import type { NativeHistoryPageParams, NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'
import { NATIVE_FILE_CHANGE } from '../../../../src/shared/desktop-protocol/native-file-change'
import { NATIVE_TOOL_OUTPUT } from '../../../../src/shared/desktop-protocol/native-tool-summary'
import { NATIVE_TOOL_IMAGES } from '../../../../src/shared/desktop-protocol/native-tool-images'
import { NATIVE_USER_IMAGES } from '../../../../src/shared/desktop-protocol/native-user-images'
import { COMPUTER_USE_AGENT_SOURCE_FIELD } from '../../../../src/shared/computer-use-agent'
import { PION_MESSAGE_IDENTITY_TYPE } from '../../../../src/shared/message-identities'

const target = { cwd: '/workspace', sessionPath: '/sdk-owned/v1.jsonl', sessionId: 'sdk-session', selectionRevision: 1 }
const header = { type: 'session', version: 3, cwd: target.cwd, id: target.sessionId, timestamp: '2026-01-01T00:00:00.000Z' }
const row = (id: string, parentId: string | null, role = 'user', content: unknown = id) => ({
  type: 'message', id, parentId, timestamp: header.timestamp, message: { role, content, timestamp: 1767225601000 }
})
const toolCall = (id: string) => ({ type: 'toolCall', name: 'read', id, arguments: {} })
const toolResult = (id: string, parentId: string, toolCallId: string, content: unknown[]) => ({
  ...row(id, parentId, 'toolResult', content),
  message: { role: 'toolResult', toolCallId, toolName: 'read', isError: false, content }
})
const display = (value: NativeHistoryPageResponse) => nativeDisplayPayload(
  { kind: 'response', id: 1, ok: true, value }, 'session.history.page'
) as { value: { page: { entries: Array<{ message: Record<string, unknown> }> } } }
const readers: NativeHistoryReader[] = []
afterEach(async () => { await Promise.all(readers.splice(0).map(reader => reader.shutdown())) })
function fixture(branch: unknown[], images?: Parameters<NativeHistoryReader['page']>[2]) {
  const snapshot = { sessionId: target.sessionId, entries: [header, ...branch], branch,
    leafId: (branch.at(-1) as { id: string } | undefined)?.id ?? null, sourceRevision: 'sdk-source-1' } as NativeHistorySourceSnapshot
  const source = vi.fn(async () => snapshot)
  const reader = new NativeHistoryReader('/unused-injected-sdk-root', source)
  readers.push(reader)
  const first = (baseRevision: string | null = null, limit = 200, selected = target, liveProbes?: string[]) => reader.page({
    target: selected, before: null, sourceRevision: null, limit,
    transfer: { snapshotId: null, offset: 0, baseRevision }, liveProbes
  }, () => {}, images) as Promise<NativeHistoryPageResponse>
  const next = (response: NativeHistoryPageResponse, patch: Partial<NativeHistoryPageParams> = {}, media = images) => reader.page({
    target: response.target, before: null, sourceRevision: response.sourceRevision, limit: 200,
    transfer: { snapshotId: response.transfer!.snapshotId, offset: response.transfer!.next,
      baseRevision: response.transfer!.baseRevision }, ...patch
  }, () => {}, media) as Promise<NativeHistoryPageResponse>
  return { reader, snapshot, source, first, next }
}

describe('fixed native history transfer over session.history.page', () => {
  it('freezes original SDK arrays/content once and completes contiguously through live appends', async () => {
    const branch = Array.from({ length: 601 }, (_, i) => row(`sdk-${i}`, i ? `sdk-${i - 1}` : null))
    const f = fixture(branch)
    let page = await f.first()
    const received = [...page.page.entries]
    expect(page.transfer).toMatchObject({ prefix: 0, offset: 0, next: 200, total: 601, done: false })
    expect(page.transfer!.snapshotId).toMatch(/^history-[0-9a-f-]{36}$/)
    branch[250]!.message.content = 'mutated after freeze'
    branch.push(row('live-append', 'sdk-600'))
    f.snapshot.entries.push(branch.at(-1)! as NativeHistorySourceSnapshot['entries'][number])
    f.snapshot.sourceRevision = 'live-source-2'
    while (!page.transfer!.done) {
      const previous = page
      page = await f.next(page)
      expect(page.page.start).toBe(previous.page.end)
      expect(page.transfer).toMatchObject({ offset: page.page.start, next: page.page.end, total: 601 })
      expect(page.page.entries.length).toBeLessThanOrEqual(200)
      received.push(...page.page.entries)
    }
    expect(received.map(entry => entry.id)).toEqual(Array.from({ length: 601 }, (_, i) => `sdk-${i}`))
    expect(received[250]!.message!.content).toEqual([{ type: 'text', text: 'sdk-250' }])
    expect(f.source).toHaveBeenCalledTimes(1)
  })

  it('supports a zero suffix and starts a new user append at the exact common prefix', async () => {
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant')])
    const original = await f.first()
    const unchanged = await f.first(original.sourceRevision)
    expect(unchanged.page.entries).toEqual([])
    expect(unchanged.transfer).toMatchObject({ prefix: 2, offset: 2, next: 2, total: 2, done: true })
    f.snapshot.branch.push(row('u2', 'a1') as NativeHistorySourceSnapshot['branch'][number])
    f.snapshot.entries.push(f.snapshot.branch.at(-1)!)
    f.snapshot.leafId = 'u2'
    f.snapshot.sourceRevision = 'sdk-source-2'
    const appended = await f.first(unchanged.sourceRevision)
    expect(appended.transfer).toMatchObject({ baseRevision: unchanged.sourceRevision, prefix: 2, offset: 2, done: true })
    expect(appended.page.entries.map(entry => entry.id)).toEqual(['u2'])
  })

  it('compares actual content even when SDK IDs and reported revision are unchanged', async () => {
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant'), row('u2', 'a1'), row('a2', 'u2', 'assistant')])
    const original = await f.first()
    f.snapshot.branch[3] = row('a2', 'u2', 'assistant', 'corrected final') as NativeHistorySourceSnapshot['branch'][number]
    const changed = await f.first(original.sourceRevision)
    expect(changed.transfer).toMatchObject({ prefix: 2, offset: 2, total: 4 })
    expect(changed.page.entries[1]!.message!.content).toEqual([{ type: 'text', text: 'corrected final' }])
  })

  it('backtracks for a later timing receipt that changes an earlier user display', async () => {
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant')])
    const original = await f.first()
    const receipt = { type: 'custom', id: 'timing', parentId: 'a1', timestamp: header.timestamp,
      customType: 'pion-turn-timing', data: { version: 1, userEntryId: 'u1', inputId: 'runtime:1',
        startedAt: 1767225601000, finishedAt: 1767225602000, durationMs: 1000, outcome: 'completed' } }
    f.snapshot.branch.push(receipt as NativeHistorySourceSnapshot['branch'][number])
    f.snapshot.entries.push(receipt as NativeHistorySourceSnapshot['entries'][number])
    f.snapshot.sourceRevision = 'timing-source-2'
    const changed = await f.first(original.sourceRevision)
    expect(changed.transfer!.prefix).toBe(0)
    expect(changed.page.entries[0]!.message!._pionTurnTiming).toMatchObject({ durationMs: 1000 })
  })

  it('distinguishes absent timing from an explicit rejected timing tombstone', async () => {
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant'), row('u2', 'a1')])
    const original = await f.first()
    const rejected = { type: 'custom', id: 'bad-timing', parentId: 'u2', timestamp: header.timestamp,
      customType: 'pion-turn-timing', data: { version: 1, userEntryId: 'u1', inputId: 'runtime:1',
        startedAt: 1767225601000, finishedAt: 1767225600000, durationMs: -1000, outcome: 'completed' } }
    f.snapshot.branch.push(rejected as NativeHistorySourceSnapshot['branch'][number])
    f.snapshot.entries.push(rejected as NativeHistorySourceSnapshot['entries'][number])
    f.snapshot.sourceRevision = 'timing-rejected'
    const changed = await f.first(original.sourceRevision)
    expect(changed.transfer!.prefix).toBe(0)
    expect(changed.page.entries[0]!.message!._pionTurnTiming).toBeNull()
  })

  it('resolves tools across chunks and replaces the affected user turn when a result arrives', async () => {
    const assistant = row('a1', 'u1', 'assistant', [{ type: 'toolCall', id: 'call-1', name: 'write',
      arguments: { path: 'note.txt', content: 'written line' } }])
    const result = { ...row('r1', 'a1', 'toolResult', [{ type: 'text', text: 'private original output' }]),
      message: { role: 'toolResult', toolCallId: 'call-1', toolName: 'write', isError: false,
        content: [{ type: 'text', text: 'private original output' }] } }
    const f = fixture([row('u1', null), assistant])
    const original = await f.first()
    f.snapshot.branch.push(result as NativeHistorySourceSnapshot['branch'][number])
    f.snapshot.entries.push(result as NativeHistorySourceSnapshot['entries'][number])
    f.snapshot.sourceRevision = 'tool-source-2'
    let page = await f.first(original.sourceRevision, 1)
    expect(page.transfer!.prefix).toBe(0)
    page = await f.next(page, { limit: 1 })
    page = await f.next(page, { limit: 1 })
    const display = nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: page }, 'session.history.page') as {
      value: { page: { entries: Array<{ message: Record<string, unknown> }> } }
    }
    expect(display.value.page.entries[0]!.message[NATIVE_FILE_CHANGE]).toMatchObject({ userEntryId: 'u1', path: 'note.txt' })
    expect(JSON.stringify(display)).not.toContain('private original output')
    expect(f.source).toHaveBeenCalledTimes(2)
  })

  it('compares the exact assistant object and resolved association while the raw result stays unchanged', () => {
    const branch = [row('u1', null), row('a1', 'u1', 'assistant', [toolCall('one'), toolCall('two')]),
      toolResult('r1', 'a1', 'one', []), toolResult('r2', 'r1', 'two', [])] as NativeHistorySourceSnapshot['branch']
    const tools = new Map(resolveHistoryTools(branch, branch))
    const link = tools.get('r2')!
    const fingerprints = (patch: Partial<HistoryToolLink> = {}) => {
      tools.set('r2', { ...link, ...patch })
      return historyTransferFingerprints(branch, new Map(), tools, { blocked: false, edited: new Set() })
    }
    const original = fingerprints()
    // Same assistant entry ID on both links, but a different assistant object on r2.
    const changed = fingerprints({ assistant: { ...link.assistant, private: true } })
    expect(changed.slice(0, 3)).toEqual(original.slice(0, 3))
    expect(changed[3]).not.toBe(original[3])
    expect(fingerprints({ assistantEntryId: 'other-assistant' })[3]).not.toBe(original[3])
    expect(fingerprints({ result: { ...link.result } })[3]).not.toBe(original[3])
    expect(fingerprints()).toEqual(original)
    link.result.content = [{ type: 'text', text: 'updated raw result' }]
    const resultChanged = fingerprints()
    expect(resultChanged.slice(0, 3)).toEqual(original.slice(0, 3))
    expect(resultChanged[3]).not.toBe(original[3])
    link.assistant.private = true
    const mutated = fingerprints()
    expect(mutated[2]).not.toBe(original[2])
    expect(mutated[3]).not.toBe(original[3])
  })

  it('invalidates earlier tool-derived projections when a later duplicate result removes their receipt', async () => {
    const assistant = row('a1', 'u1', 'assistant', [{ type: 'toolCall', id: 'call', name: 'write',
      arguments: { path: 'note.txt', content: 'line' } }])
    const result = { ...row('r1', 'a1', 'toolResult'), message: { role: 'toolResult', toolCallId: 'call',
      toolName: 'write', isError: false, content: [{ type: 'text', text: 'private' }] } }
    const f = fixture([row('u1', null), assistant, result, row('u2', 'r1')])
    const original = await f.first()
    expect(display(original).value.page.entries[2]!.message[NATIVE_FILE_CHANGE]).toMatchObject({ userEntryId: 'u1' })
    const duplicate = { ...result, id: 'r2', parentId: 'u2' }
    f.snapshot.branch.push(duplicate as NativeHistorySourceSnapshot['branch'][number])
    f.snapshot.entries.push(duplicate as NativeHistorySourceSnapshot['entries'][number])
    f.snapshot.leafId = duplicate.id
    const changed = await f.first(original.sourceRevision)
    expect(changed.transfer!.prefix).toBe(0) // The duplicate is in a later user turn.
    expect(JSON.stringify(display(changed))).not.toContain(NATIVE_FILE_CHANGE)
  })

  it('keeps tool images pinned across pages and blocks them after a same-revision private sibling mutation', async () => {
    const sibling: ReturnType<typeof toolCall> & { private?: boolean } = toolCall('sibling')
    const assistant = row('a2', 'u2', 'assistant', [toolCall('one'), toolCall('two'), sibling])
    // No JPEG helper: check receipt admission without invoking the pixel codec.
    const image = { type: 'image', mimeType: 'image/jpeg', data: Buffer.from('original tool bytes').toString('base64') }
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant'), row('u2', 'a1'), assistant,
      toolResult('r1', 'a2', 'one', [image]), toolResult('r2', 'r1', 'two', [{ type: 'text', text: 'opaque' }, image]),
      toolResult('r3', 'r2', 'sibling', [{ type: 'text', text: 'ordinary result' }])], { assertSelected: () => {} })
    const original = await f.first(null, 5)
    const receipt = (partIndex: number) => ({ version: 1, assistantEntryId: 'a2', kind: 'inline',
      items: [{ partIndex, thumbnail: null }], omitted: 0 })
    expect(display(original).value.page.entries[4]!.message[NATIVE_TOOL_IMAGES]).toEqual(receipt(0))
    sibling.private = true // The linked calls themselves are still public.
    const continuation = await f.next(original)
    const entries = display(continuation).value.page.entries
    expect(entries[0]!.message[NATIVE_TOOL_IMAGES]).toEqual(receipt(1))
    expect(entries[1]!.message).not.toHaveProperty(NATIVE_TOOL_IMAGES)
    const changed = await f.first(continuation.sourceRevision)
    expect(changed.sourceRevision).toBe(original.sourceRevision)
    expect(changed.transfer).toMatchObject({ prefix: 2, offset: 2, done: true })
    expect(JSON.stringify(display(changed))).not.toContain(NATIVE_TOOL_IMAGES)
  })

  it('pins text-only roots and cuts the comparison base on a fresh mode change in either direction', async () => {
    const image = { type: 'image', mimeType: 'image/jpeg', data: 'YWJj' }
    const f = fixture([row('u1', null), row('u2', 'u1', 'user', [image])])
    const text = await f.first(null, 1)
    const media = { assertSelected: vi.fn() }
    const last = await f.next(text, {}, media)
    expect(JSON.stringify(display(last))).not.toContain(NATIVE_USER_IMAGES)
    expect(media.assertSelected).not.toHaveBeenCalled()
    const fresh = (images: Parameters<NativeHistoryReader['page']>[2]) => f.reader.page({ target, before: null,
      sourceRevision: null, limit: 200, transfer: { snapshotId: null, offset: 0, baseRevision: last.sourceRevision }
    }, () => {}, images) as Promise<NativeHistoryPageResponse>
    const selected = await fresh(media)
    expect(selected.transfer).toMatchObject({ baseRevision: null, prefix: 0, next: 2 })
    expect(display(selected).value.page.entries[1]!.message).toHaveProperty(NATIVE_USER_IMAGES)
    const jpeg = vi.fn(async () => { throw new Error('no derivative') })
    expect((await fresh({ ...media, jpeg })).transfer).toMatchObject({ baseRevision: null, prefix: 0, next: 2 })
    expect(jpeg).toHaveBeenCalledOnce()
    const unselected = await f.first(selected.sourceRevision)
    expect(unselected.transfer).toMatchObject({ baseRevision: null, prefix: 0, next: 2 })
    expect(JSON.stringify(display(unselected))).not.toContain(NATIVE_USER_IMAGES)
  })

  it('checks shared scope guards once per publication check, independent of the number of chunks', async () => {
    const f = fixture([row('a', null), row('b', 'a'), row('c', 'b')])
    const owner = vi.fn(), selected = vi.fn()
    let page: NativeHistoryPageResponse | undefined
    for (let offset = 0; offset < 3; offset++) {
      page = await f.reader.page({ target, limit: 1, before: null, sourceRevision: page?.sourceRevision ?? null,
        transfer: { snapshotId: page?.transfer?.snapshotId ?? null, baseRevision: null, offset }
      }, owner, { assertSelected: selected }) as NativeHistoryPageResponse
    }
    expect(page?.transfer?.done).toBe(true)
    owner.mockClear(); selected.mockClear()
    historyPublications.get(page!)!.current()
    expect(owner).toHaveBeenCalledOnce()
    expect(selected).toHaveBeenCalledOnce()
  })

  it('rechecks an earlier continuation selection after a later projection await', async () => {
    let middleLive = true
    const jpg = { type: 'image', mimeType: 'image/jpeg', data: 'YWJj' }
    const f = fixture([row('u1', null), row('u2', 'u1'), row('u3', 'u2', 'user', [jpg])], {
      assertSelected: () => {}, jpeg: async () => { throw new Error('unused') }
    })
    const first = await f.first(null, 1)
    const middle = await f.next(first, { limit: 1 }, { assertSelected: () => {
      if (!middleLive) throw new Error('retired')
    }, jpeg: async () => { throw new Error('unused') } })
    await expect(f.next(middle, {}, { assertSelected: () => {}, jpeg: async () => {
      middleLive = false; throw new Error('no derivative')
    } })).rejects.toThrow()
    const fresh = await f.first(middle.sourceRevision)
    expect(fresh.transfer).toMatchObject({ baseRevision: null, prefix: 0, done: true })
  })

  it('retires the pinned stream when its original selected-image authority retires', async () => {
    const f = fixture([row('u1', null), row('u2', 'u1')])
    let selected = true
    const page = await f.reader.page({ target, before: null, sourceRevision: null, limit: 1,
      transfer: { snapshotId: null, offset: 0, baseRevision: null } }, () => {}, {
      assertSelected: () => { if (!selected) throw new Error('selection retired') }
    }) as NativeHistoryPageResponse
    selected = false
    await expect(f.next(page)).rejects.toThrow()
    expect(f.source).toHaveBeenCalledTimes(1)
  })

  it('shrinks only the forward end by actual G1 budget, deriving retained rows once', async () => {
    const ids = ['u1', 'a1', 'r1', 'r2', ...Array.from({ length: 206 }, (_, i) => `${'\u0001'.repeat(490)}-${i}`)]
    const writes = toolResult('r2', 'r1', 'write-one', [{ type: 'text', text: 'done' }])
    writes.message.toolName = 'write'
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant', [
      { ...toolCall('read-one'), arguments: { path: 'notes.txt' } },
      { ...toolCall('write-one'), name: 'write', arguments: { path: 'notes.txt', content: 'written line' } }
    ]), toolResult('r1', 'a1', 'read-one', [{ type: 'text', text: 'read preview' }]), writes,
    ...ids.slice(4).map((id, i) => ({ ...row(id, ids[i + 3]!), type: 'model_change' }))])
    const summary = vi.spyOn(toolProjection, 'historyToolSummary')
    let page: NativeHistoryPageResponse
    try {
      page = await f.first()
      expect(page.page.start).toBe(0)
      expect(page.page.end).toBeLessThan(200)
      expect(summary).toHaveBeenCalledTimes(2)
    } finally { summary.mockRestore() }
    const firstRows = display(page).value.page.entries
    expect(firstRows[2]!.message[NATIVE_TOOL_OUTPUT]).toMatchObject({ text: 'read preview' })
    expect(firstRows[3]!.message[NATIVE_FILE_CHANGE]).toMatchObject({ userEntryId: 'u1', diff: '+1 written line' })
    const received: string[] = []
    for (;;) {
      expect(page.transfer).toMatchObject({ offset: page.page.start, next: page.page.end, total: ids.length })
      const envelope = nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: page }, 'session.history.page')
      expect(Buffer.byteLength(JSON.stringify(envelope))).toBeLessThanOrEqual(NATIVE_HISTORY_RESPONSE_BYTES)
      received.push(...page.page.entries.map(entry => entry.id))
      if (page.transfer!.done) break
      const previous = page
      page = await f.next(page)
      expect(page.page.start).toBe(previous.page.end)
    }
    expect(received).toEqual(ids)
    expect(f.source).toHaveBeenCalledTimes(1)
  })

  it('derives each eligible frozen part once across a G1 split, and charges hits to the new block', async () => {
    // 40 long ID/parent pairs exceed the real G1 metadata budget; either half fits.
    const ids = Array.from({ length: 40 }, (_, i) => `${'p'.repeat(480)}-${i}`)
    const raster = (r: number) => ({ width: 1, height: 1, rgba: Uint8Array.of(r, 33, 44, 255) })
    const png = { type: 'image', mimeType: 'image/png', data: Buffer.from(await encodeNativePreviewPng(raster(10), 0)).toString('base64') }
    const jpg = { type: 'image', mimeType: 'image/jpeg', data: Buffer.from('private jpeg fixture').toString('base64') }
    const text = { type: 'text', text: 'note' }
    const branch = ids.map((id, i) => {
      const parent = ids[i - 1] ?? null
      if (i === 0) return row(id, parent, 'user', [text, jpg, jpg, png])
      if (i === 19) return row(id, parent, 'assistant', [toolCall('one'), toolCall('two')])
      if (i === 20) return toolResult(id, parent!, 'one', [text, png, png, png, png, png])
      if (i === 21) return toolResult(id, parent!, 'two', [png])
      return row(id, parent, 'user', 'note')
    })
    const blue = await encodeNativePreviewPng(raster(10)), red = await encodeNativePreviewPng(raster(200))
    const thumbnail = (bytes: Uint8Array) => ({ mimeType: 'image/png', width: 1, height: 1, data: Buffer.from(bytes).toString('base64') })
    let selected = true
    const helper = vi.fn(async (bytes: Uint8Array) => Buffer.from(bytes).toString('base64') === jpg.data ? red : blue)
    const f = fixture(branch, { assertSelected: () => { if (!selected) throw new Error('retired') }, jpeg: helper })
    const sources = () => helper.mock.calls.map(([bytes]) => Buffer.from(bytes).toString('base64'))
    const first = await f.first(null, ids.length)
    expect(first.transfer).toMatchObject({ offset: 0, next: 20, done: false })
    expect(first.page.entries.map(entry => entry.id)).toEqual(ids.slice(0, 20))
    // The rejected trial reached two distinct tool parts beyond the first block.
    expect(sources()).toEqual([jpg.data, png.data, png.data, png.data])
    expect(display(first).value.page.entries[0]!.message[NATIVE_USER_IMAGES]).toEqual({ version: 1, omitted: 0,
      items: [{ partIndex: 1, thumbnail: thumbnail(red) }, { partIndex: 2, thumbnail: null }, { partIndex: 3, thumbnail: thumbnail(blue) }] })

    // Service dispatch captures fresh guard/helper closures for each request.
    const continuationMedia = { assertSelected: () => {}, jpeg: (bytes: Uint8Array) => helper(bytes) }
    const last = await f.next(first, {}, continuationMedia)
    expect(last.transfer).toMatchObject({ offset: 20, next: 40, done: true })
    expect(last.page.entries.map(entry => entry.id)).toEqual(ids.slice(20))
    expect(sources().slice(4)).toEqual([png.data, png.data]) // two carried hits, two new pixels
    const entries = display(last).value.page.entries
    const inline = { version: 1, kind: 'inline', assistantEntryId: ids[19] }
    expect(entries[0]!.message[NATIVE_TOOL_IMAGES]).toEqual({ ...inline, omitted: 1,
      items: [1, 2, 3, 4].map(partIndex => ({ partIndex, thumbnail: thumbnail(blue) })) })
    expect(entries[1]!.message[NATIVE_TOOL_IMAGES]).toEqual({ ...inline, omitted: 0, items: [{ partIndex: 0, thumbnail: null }] })
    expect(JSON.stringify(entries)).not.toContain(png.data)

    // A fresh transfer with the same source and revision earns each derivative again.
    const fresh = await f.first(null, ids.length)
    expect(sources().slice(6)).toEqual([jpg.data, png.data, png.data, png.data])
    selected = false
    expect(JSON.stringify(display(first))).not.toContain(NATIVE_USER_IMAGES)
    expect(JSON.stringify(display(last))).not.toContain(NATIVE_TOOL_IMAGES)
    await expect(f.next(fresh, {}, continuationMedia)).rejects.toThrow()
    expect(helper).toHaveBeenCalledTimes(10)
  })

  it('uses frozen scoped identities with empty probes and rejects both directions of ambiguity', async () => {
    const receipt = (id: string, parentId: string, entryId: string, input: string) => ({
      type: 'custom' as const, id, parentId, timestamp: header.timestamp, customType: PION_MESSAGE_IDENTITY_TYPE,
      data: { version: 1, runtimeId: 'rt', inputId: `rt:message:${input}`, entryId, role: 'user',
        cwd: target.cwd, sessionPath: target.sessionPath, sessionId: target.sessionId }
    })
    const good = receipt('good', 'u1', 'u1', 'ok')
    const f = fixture([row('u1', null), good, row('u2', 'good'), row('u3', 'u2'), row('u4', 'u3'),
      receipt('r2', 'u4', 'u2', 'shared'), receipt('r3', 'r2', 'u3', 'shared'),
      receipt('r4', 'r3', 'u4', 'one'), receipt('r5', 'r4', 'u4', 'two')])
    f.snapshot.entries.push(row('discarded', 'u1') as NativeHistorySourceSnapshot['entries'][number],
      receipt('discarded-claim', 'discarded', 'u1', 'wrong'))
    const first = await f.first(null, 1, target, [])
    expect(first.liveMatches).toEqual([{ entryId: 'u1', inputId: 'rt:message:ok', position: 0 }])
    good.data.inputId = 'rt:message:changed'
    const next = await f.next(first, { liveProbes: ['sdk:discarded', 'sdk:u2', 'input:rt:message:ok',
      'input:rt:message:shared', 'input:rt:message:one', 'input:rt:message:wrong'] })
    expect(next.liveMatches).toEqual([{ entryId: 'u2', position: 2 }, { entryId: 'discarded', position: null },
      { entryId: 'u1', inputId: 'rt:message:ok', position: 0 }])
    expect(f.source).toHaveBeenCalledTimes(1)
    const fresh = await f.first(next.sourceRevision, 1, target, [])
    expect(fresh.liveMatches).toEqual([{ entryId: 'u1', inputId: 'rt:message:changed', position: 0 }])
  })

  it('applies selected edits and discarded-branch taint to image projection and prefix comparison', async () => {
    const data = Buffer.from('private original image fixture').toString('base64')
    const image = { type: 'image', mimeType: 'image/jpeg', data }
    const f = fixture([row('u1', null, 'user', [image]), row('u2', 'u1', 'user', [image])])
    const edit = { type: 'context_edit' as const, id: 'edit', parentId: 'u2', timestamp: header.timestamp,
      targetId: 'u2', replacement: null }
    f.snapshot.entries.push({ ...edit, id: 'discarded-edit', parentId: 'u1', targetId: 'u1' })
    let selected = true
    const first = (baseRevision: string | null) => f.reader.page({ target, before: null, sourceRevision: null, limit: 200,
      transfer: { snapshotId: null, offset: 0, baseRevision } }, () => {}, {
      assertSelected: () => { if (!selected) throw new Error('selection retired') }
    }) as Promise<NativeHistoryPageResponse>
    const display = (value: NativeHistoryPageResponse) =>
      JSON.stringify(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value }, 'session.history.page'))
    const original = await first(null)
    const serialized = display(original)
    expect(serialized.split(NATIVE_USER_IMAGES)).toHaveLength(3)
    expect(serialized).not.toContain(data)
    f.snapshot.entries.push(edit)
    f.snapshot.branch.push(edit)
    f.snapshot.leafId = edit.id
    const edited = await first(original.sourceRevision)
    expect(edited.transfer!.prefix).toBe(1)
    expect(display(edited)).not.toContain(NATIVE_USER_IMAGES)
    const tainted = { type: 'text' as const, text: 'private source', [COMPUTER_USE_AGENT_SOURCE_FIELD]: true }
    f.snapshot.entries.push({ ...edit, id: 'discarded-taint', parentId: 'u1', replacement: { content: [tainted] } })
    const blocked = await first(edited.sourceRevision)
    expect(blocked.transfer!.prefix).toBe(0)
    expect(display(blocked)).not.toContain(NATIVE_USER_IMAGES)
    selected = false
    expect(display(original)).not.toContain(NATIVE_USER_IMAGES)
  })

  it('bounds the landmark snippet across text parts without splitting a codepoint', async () => {
    const leading = 'x'.repeat(157)
    const f = fixture([row('u1', null, 'user', [{ type: 'text', text: `${leading}\0` },
      { type: 'text', text: `😀${'long body '.repeat(8000)}` }])])
    const index = await f.reader.index({ target, sourceRevision: null }, () => {})
    if ('sourceInvalidated' in index) throw new Error('Unexpected source invalidation')
    expect(index.index.landmarks[0]?.snippet).toBe(`${leading}\uFFFD\n`)
  })

  it('requires the exact opaque stream, contiguous offset, base and pinned revision', async () => {
    const f = fixture([row('u1', null), row('u2', 'u1')])
    const page = await f.first(null, 1)
    for (const patch of [
      { sourceRevision: 'new-current-source' },
      { transfer: { snapshotId: page.transfer!.snapshotId, offset: 0, baseRevision: null } },
      { transfer: { snapshotId: page.transfer!.snapshotId, offset: 1, baseRevision: 'wrong-base' } },
      { transfer: { snapshotId: 'history-00000000-0000-0000-0000-000000000000', offset: 1, baseRevision: null } }
    ]) await expect(f.next(page, patch)).rejects.toThrow()
    expect((await f.next(page)).transfer!.done).toBe(true)
    expect(f.source).toHaveBeenCalledTimes(1)
  })

  it('falls back to full transfer for unknown bases and retires prior selection snapshots', async () => {
    const f = fixture([row('u1', null), row('u2', 'u1')])
    const completed = await f.first()
    expect((await f.first('missing-base')).transfer!.prefix).toBe(0)
    const active = await f.first(completed.sourceRevision, 1, { ...target, selectionRevision: 2 })
    expect(active.transfer!.prefix).toBe(0)
    await expect(f.next(active, { target })).rejects.toThrow()
    const restarted = await f.first(completed.sourceRevision)
    expect(restarted.transfer!.prefix).toBe(0)
  })
})
