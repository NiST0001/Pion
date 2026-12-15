import { assistantErrorKind } from '../../../../src/host/native/conversation/assistant-error'
import { PassThrough } from 'node:stream'
import * as historyTransfer from '../../../../src/host/native/conversation/history-transfer'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { AGENT_HELLO, type AgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'
import { NativeHistoryReader, NATIVE_HISTORY_RESPONSE_BYTES, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { encodeHistoryEnvelope } from '../../../../src/host/native/conversation/history-encoding'
import * as historyEncoding from '../../../../src/host/native/conversation/history-encoding'
import { resolveHistoryTools, type HistoryToolLink } from '../../../../src/host/native/conversation/history-file-changes'
import { encodedHistoryIndexes, encodedHistoryPages, historyPublications, historyTransferFingerprints } from '../../../../src/host/native/conversation/history-transfer'
import * as toolProjection from '../../../../src/host/native/conversation/tool-summary'
import type { NativeHistoryPageParams, NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'
import { NATIVE_FILE_CHANGE } from '../../../../src/shared/desktop-protocol/native-file-change'
import { NATIVE_TOOL_OUTPUT, NATIVE_TOOL_SUMMARY } from '../../../../src/shared/desktop-protocol/native-tool-summary'
import { NATIVE_TOOL_IMAGES } from '../../../../src/shared/desktop-protocol/native-tool-images'
import { NATIVE_USER_IMAGES } from '../../../../src/shared/desktop-protocol/native-user-images'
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
) as { value: { page: { entries: Array<{ id: string; message: Record<string, unknown> }> } } }
const readers: NativeHistoryReader[] = []
afterEach(async () => { await Promise.all(readers.splice(0).map(reader => reader.shutdown())) })
function fixture(branch: unknown[], images?: Parameters<NativeHistoryReader['page']>[2]) {
  const snapshot = { sessionId: target.sessionId, entries: [header, ...branch] as Array<NativeHistorySourceSnapshot['entries'][number]>,
    branch: branch as Array<NativeHistorySourceSnapshot['branch'][number]>, leafId: (branch.at(-1) as { id: string } | undefined)?.id ?? null,
    sourceRevision: 'sdk-source-1', contextEntries: undefined as NativeHistorySourceSnapshot['contextEntries'] } satisfies NativeHistorySourceSnapshot
  const source = vi.fn(async (): Promise<NativeHistorySourceSnapshot> => snapshot)
  const reader = new NativeHistoryReader('/unused-injected-sdk-root', source)
  readers.push(reader)
  const first = (baseRevision: string | null = null, limit: number | null = 200, selected = target, liveProbes?: string[], context?: true) => reader.page({
    target: selected, before: null, sourceRevision: null, limit,
    transfer: { snapshotId: null, offset: 0, baseRevision }, liveProbes, context
  }, () => {}, images) as Promise<NativeHistoryPageResponse>
  const next = (response: NativeHistoryPageResponse, patch: Partial<NativeHistoryPageParams> = {}, media = images) => reader.page({
    target: response.target, before: null, sourceRevision: response.sourceRevision, limit: 200,
    transfer: { snapshotId: response.transfer!.snapshotId, offset: response.transfer!.next,
      baseRevision: response.transfer!.baseRevision }, ...patch
  }, () => {}, media) as Promise<NativeHistoryPageResponse>
  const indexParams = (response: NativeHistoryPageResponse) => ({ target: response.target,
    sourceRevision: response.sourceRevision, snapshotId: response.transfer!.snapshotId })
  return { reader, snapshot, source, first, next, indexParams }
}

function requireIndex(value: Awaited<ReturnType<NativeHistoryReader['index']>>) {
  if ('sourceInvalidated' in value) throw new Error('Expected a frozen index')
  return value
}

// Direct reader cases have no pipe. Supply its success callback explicitly.
const delivered = (page: NativeHistoryPageResponse) => {
  expect(page.transfer?.done).toBe(true)
  historyPublications.get(page)!.publishedLast()
}

function historyPipe(reader: NativeHistoryReader, onPage?: (page: NativeHistoryPageResponse) => void,
  images?: Parameters<NativeHistoryReader['page']>[2]) {
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const paths = { userData: '/unused', sdkAgentDir: '/unused', nodeExecutable: '/unused', runtimeEntry: '/unused', readOnly: false }
  const service = { request: async ({ params }: AgentRequest) => {
    const page = await reader.page(params as NativeHistoryPageParams, () => {}, images) as NativeHistoryPageResponse
    onPage?.(page)
    return page
  }, retire: vi.fn(), shutdown: async () => {} }
  const server = serveAgentPipe(input, output, paths, async () => service as never)
  void server.catch(() => {})
  return { output, peer, server,
    send: (id: number, params: NativeHistoryPageParams) => peer.send({ kind: 'request', id, method: 'session.history.page', params }),
    async start() {
      await peer.text(AGENT_HELLO)
      await peer.next(); await peer.next()
      await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'], responseChunks: true })
      expect(await peer.next()).toMatchObject({ kind: 'ready' })
    },
    async stop() {
      await peer.send({ kind: 'shutdown' })
      expect(await peer.next()).toMatchObject({ kind: 'stopped' })
      await server
    },
    async close() { output.uncork(); input.destroy(); output.destroy(); await server.catch(() => {}) }
  }
}

describe('fixed native history transfer over session.history.page', () => {
  it.each([
    ['prompt is too long: 105 tokens > 100 maximum', 'context'],
    ['429 subscription_sharing_usage_limit_exceeded', 'quota'],
    ['429 Too Many Requests', 'rate-limit'],
    ['Provider returned an empty response', 'retryable'],
    ['stream disconnected before completion', 'interrupted'],
    ['request timed out', 'timeout']
  ])('classifies SDK failures: %s', (errorMessage, kind) => {
    expect(assistantErrorKind({ role: 'assistant', stopReason: 'error', errorMessage })).toBe(kind)
  })

  it('classifies long provider failures while keeping the entire diagnostic private', async () => {
    const failed = row('failure', null, 'assistant', [])
    Object.assign(failed.message, { stopReason: 'error', errorMessage: 'private diagnostic '.repeat(500) + 'HTTP 429' })
    const page = display(await fixture([failed]).first())
    expect(page.value.page.entries[0].message._pionAssistantError).toBe('rate-limit')
    expect(JSON.stringify(page)).not.toContain('private diagnostic')
  })

  it('streams a complete large tool without raw hashes, then lazily compares a changed snapshot', async () => {
    const body = 'large tool output '.repeat(100_000)
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant', [toolCall('call')]),
      toolResult('r1', 'a1', 'call', [{ type: 'text', text: body }])])
    const hashes = vi.spyOn(historyTransfer, 'scanHistoryFingerprints')
    let first = await f.first(null, null)
    expect(hashes).not.toHaveBeenCalled()
    while (!first.transfer!.done) {
      first = await f.next(first, { limit: null })
    }
    const output = display(first).value.page.entries.at(-1)!.message[NATIVE_TOOL_OUTPUT] as { text: string }
    expect(output.text === body).toBe(true)
    delivered(first)
    expect(hashes).not.toHaveBeenCalled()
    f.snapshot.sourceRevision = 'changed-tool'
    const result = f.snapshot.branch[2]!
    if (result.type !== 'message' || result.message.role !== 'toolResult') throw new Error('Expected result')
    result.message.content = [{ type: 'text', text: `${body}changed` }]
    let changed = await f.first(first.sourceRevision, null)
    expect(hashes).toHaveBeenCalled()
    expect(changed.transfer).toMatchObject({ baseRevision: first.sourceRevision, prefix: 0 })
    while (!changed.transfer!.done) changed = await f.next(changed, { limit: null })
    const nextOutput = display(changed).value.page.entries.at(-1)!.message[NATIVE_TOOL_OUTPUT] as { text: string }
    expect(nextOutput.text === `${body}changed`).toBe(true)
  })

  it('reuses the actual immutable snapshot without building comparison hashes', async () => {
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant', 'answer')])
    f.source.mockResolvedValue({ ...f.snapshot, immutableEntries: true })
    const hashes = vi.spyOn(historyTransfer, 'scanHistoryFingerprints')
    const first = await f.first()
    delivered(first)
    const unchanged = await f.first(first.sourceRevision)
    expect(unchanged.transfer).toMatchObject({ baseRevision: first.sourceRevision, prefix: 2, done: true })
    expect(hashes).not.toHaveBeenCalled()
  })

  it('retires the same immutable snapshot base when its selected-image authority changes', async () => {
    let selected = true
    const assertSelected = () => { if (!selected) throw new Error('retired selection') }
    const f = fixture([row('u1', null)], { assertSelected })
    f.source.mockResolvedValue({ ...f.snapshot, immutableEntries: true })
    const first = await f.first()
    delivered(first)
    selected = false
    const fresh = await f.reader.page({ target, before: null, sourceRevision: null, limit: null,
      transfer: { snapshotId: null, offset: 0, baseRevision: first.sourceRevision }
    }, () => {}, { assertSelected: () => {} }) as NativeHistoryPageResponse
    expect(fresh.transfer).toMatchObject({ baseRevision: null, prefix: 0, next: 1, done: true })
  })

  it('compares a replacement privacy context even when immutable physical entries are shared', async () => {
    const user = row('u1', null, 'user', 'original')
    const f = fixture([user])
    const source = { ...f.snapshot, immutableEntries: true as const,
      contextEntries: [user] as NativeHistorySourceSnapshot['branch'] }
    f.source.mockResolvedValue(source)
    const first = await f.first()
    delivered(first)
    const hidden = { ...user, message: { ...user.message, redacted: true } }
    f.source.mockResolvedValue({ ...source, contextEntries: [hidden] as NativeHistorySourceSnapshot['branch'] })
    const changed = await f.first(first.sourceRevision)
    expect(changed.transfer).toMatchObject({ baseRevision: first.sourceRevision, prefix: 0, done: true })
    expect(display(changed).value.page.entries[0]).not.toHaveProperty('message')
  })

  it('returns 41 SDK context slots before indexing, then pages landmarks and selected body from the same frozen branch', async () => {
    const old = row('old', null)
    const readOldBody = vi.fn(() => 'old text')
    Object.defineProperty(old.message, 'content', { get: readOldBody })
    const active = Array.from({ length: 40 }, (_, i) => row(`sdk-${i}`, i === 0 ? old.id : i === 1 ? 'compacted' : `sdk-${i - 1}`,
      'user', [{ type: 'text', text: 'x'.repeat(2048) }, { type: 'text', text: 'redacted fixture', redacted: true }]))
    const compaction = { type: 'compaction', id: 'compacted', parentId: active[0]!.id, timestamp: header.timestamp,
      summary: 'SDK summary', firstKeptEntryId: active[0]!.id, tokensBefore: 128_000, systemMessage: 'private fixture' }
    const selected = vi.fn()
    const f = fixture([old, active[0]!, compaction, ...active.slice(1)], { assertSelected: selected })
    const pinned = { ...f.snapshot, immutableEntries: true as const,
      contextEntries: [compaction as NativeHistorySourceSnapshot['branch'][number], ...f.snapshot.branch.filter(entry => entry.id.startsWith('sdk-'))] }
    f.source.mockResolvedValue(pinned)
    const preview = await f.first('older-base', null, target, [], true)
    expect(preview).toMatchObject({ context: true, page: { start: 0, end: 41, total: 41, leafId: 'sdk-39' },
      transfer: { baseRevision: null, prefix: 0, offset: 0, next: 0, total: 42, done: false } })
    expect(preview.liveMatches).toBeUndefined()
    expect(readOldBody).not.toHaveBeenCalled()
    const wire = JSON.parse(encodeHistoryEnvelope(Number.MAX_SAFE_INTEGER, encodedHistoryPages.get(preview)!.plain).toString())
    expect(wire.id).toBe(Number.MAX_SAFE_INTEGER)
    expect(wire.value.page.entries[0]).toEqual({ type: 'compaction', id: compaction.id, parentId: compaction.parentId,
      timestamp: compaction.timestamp })
    expect(JSON.stringify(wire)).not.toMatch(/SDK summary|private fixture|redacted fixture/)
    f.source.mockResolvedValue({ ...f.snapshot, sourceRevision: 'new-revision' })
    const params = f.indexParams(preview)
    const expected = f.snapshot.branch.flatMap((entry, entryIndex) => entry.type === 'message' && entry.message.role === 'user'
      ? [{ entryId: entry.id, entryIndex, snippet: entry.id === 'old' ? 'old text' : 'x'.repeat(160),
          timestamp: header.timestamp, messageTimestamp: 1767225601000 }] : [])
    const publications = new Set([historyPublications.get(preview)])
    for (const [cursor, end] of [[0, 17], [17, 34], [34, 41]] as const) {
      const page = requireIndex(await f.reader.index({ ...params, cursor, limit: 17 }, selected))
      expect(page).toEqual({ target, sourceRevision: preview.sourceRevision,
        index: { sessionPath: target.sessionPath, leafId: 'sdk-39', totalEntries: 42,
          landmarks: expected.slice(cursor, end).map((mark, i) => ({ ...mark, ordinal: cursor + i + 1 })) },
        indexPage: { start: cursor, end, total: 41 } })
      const publication = historyPublications.get(page)
      expect(publication).toBeDefined()
      expect(publications.has(publication)).toBe(false)
      publications.add(publication)
    }
    expect(readOldBody).toHaveBeenCalledOnce() // cached metadata, no fingerprint pass
    expect(f.source).toHaveBeenCalledOnce()
    const complete = await f.next(preview, { limit: null })
    expect(complete.context).toBeUndefined()
    expect(complete.sourceRevision).toBe(preview.sourceRevision)
    expect(complete.transfer).toMatchObject({ snapshotId: preview.transfer!.snapshotId, offset: 0, next: 42, done: true })
    expect(complete.page.entries.map(entry => entry.id)).toEqual(f.snapshot.branch.map(entry => entry.id))
    expect(readOldBody.mock.calls.length).toBeGreaterThan(1)
    expect(f.source).toHaveBeenCalledOnce()
  })

  it('rejects an in-flight A index after selecting B, and preserves B against mismatched or expired snapshot pages', async () => {
    const snippet = '😀'.repeat(80)
    const branch = Array.from({ length: 260 }, (_, i) => row(`a-${i}`, i ? `a-${i - 1}` : null, 'user', snippet))
    let entered!: () => void
    const readingA = new Promise<void>(resolve => { entered = resolve })
    Object.defineProperty(branch[0]!.message, 'content', { get: () => { entered(); return 'A' } })
    const f = fixture(branch)
    f.source.mockResolvedValue({ ...f.snapshot, immutableEntries: true, contextEntries: f.snapshot.branch.slice(-1) })
    f.reader.selectSdkSource(target)
    const a = await f.first(null, null, target, undefined, true)
    const stale = expect(f.reader.index(f.indexParams(a), () => {})).rejects.toThrow('Native history unavailable')
    await readingA // A is already preparing the index, and the branch scan yields.
    const bTarget = { ...target, sessionPath: '/sdk-owned/b.jsonl', sessionId: 'b-session', selectionRevision: 2 }
    f.reader.selectSdkSource(bTarget)
    f.source.mockResolvedValue({ ...f.snapshot, sessionId: bTarget.sessionId, sourceRevision: 'sdk-source-b',
      contextEntries: f.snapshot.branch.slice(-1), immutableEntries: true })
    const b = await f.first(null, null, bTarget, undefined, true)
    await stale
    const params = f.indexParams(b)
    for (const invalid of [f.indexParams(a), { ...params, target: a.target },
      { ...params, snapshotId: a.transfer!.snapshotId }, { ...params, sourceRevision: a.sourceRevision }]) {
      await expect(f.reader.index(invalid, () => {})).rejects.toThrow('Native history unavailable')
    }
    const first = requireIndex(await f.reader.index(params, () => {}))
    expect(first.indexPage.end).toBe(branch.length) // Actual encoded frame fits; no metadata quota.
    let indexed = first
    for (let cursor = 0; cursor < branch.length;) {
      const { start, end, total } = indexed.indexPage
      expect({ start, total }).toEqual({ start: cursor, total: branch.length })
      expect(end).toBeGreaterThan(start)
      expect(indexed.index.landmarks.map(mark => [mark.entryId, mark.snippet]))
        .toEqual(branch.slice(start, end).map((entry, i) => [entry.id, start + i === 0 ? 'A' : snippet]))
      cursor = end
      if (cursor < branch.length) indexed = requireIndex(await f.reader.index({ ...params, cursor }, () => {}))
    }
    expect((await f.next(b, { limit: null })).transfer).toMatchObject({ offset: 0, next: 260, done: true })
    await expect(f.reader.index(params, () => {})).rejects.toThrow('Native history unavailable')
    expect(f.source).toHaveBeenCalledTimes(2)
  })

  it('does not turn a single oversized index row into one request per remaining user', async () => {
    const large = '界'.repeat(350_000)
    const tail = Array.from({ length: 300 }, (_, i) => row(`u${i}`, i ? `u${i - 1}` : large))
    const f = fixture([row(large, null, 'user', 'first'), ...tail])
    f.snapshot.contextEntries = f.snapshot.branch.slice(-1)
    const params = f.indexParams(await f.first(null, null, target, undefined, true))
    const first = requireIndex(await f.reader.index(params, () => {}))
    expect(first.indexPage).toEqual({ start: 0, end: 1, total: 301 })
    expect(first.index.landmarks[0]?.entryId).toBe(large)
    const next = requireIndex(await f.reader.index({ ...params, cursor: 1 }, () => {}))
    expect(next.indexPage).toEqual({ start: 1, end: 301, total: 301 })
    expect(next.index.landmarks.map(item => item.entryId)).toEqual(tail.map(item => item.id))
    expect(JSON.parse(encodedHistoryIndexes.get(next)!.plain)).toEqual(next)
    expect(f.source).toHaveBeenCalledOnce()
  })

  it('packs each index frame once from the frozen snapshot', async () => {
    const snippet = '😀'.repeat(80)
    const branch = Array.from({ length: 4097 }, (_, i) => row(`sdk-${i}`, i ? `sdk-${i - 1}` : null, 'user', snippet))
    const f = fixture(branch)
    const pinned = { ...f.snapshot, immutableEntries: true as const, contextEntries: f.snapshot.branch.slice(-1) }
    f.source.mockResolvedValue(pinned)
    const context = await f.first(null, null, target, undefined, true)
    const register = vi.spyOn(historyEncoding, 'registerEncodedHistoryIndex')
    const attempts = () => register.mock.calls.map(([page]) => page.index.landmarks.length)
    const read = async (cursor = 0, limit?: number) => {
      register.mockClear()
      return requireIndex(await f.reader.index({ ...f.indexParams(context), cursor, limit }, () => {}))
    }

    const { end: chunk } = (await read()).indexPage
    expect(register).toHaveBeenCalledOnce()
    expect(register.mock.results[0]?.type).toBe('return')
    expect(chunk).toBeGreaterThan(3)
    expect(chunk).toBeLessThan(branch.length)
    for (let cursor = chunk; cursor < branch.length;) {
      const page = await read(cursor)
      const end = page.indexPage.end
      expect(end).toBeGreaterThan(cursor)
      expect(page.index.landmarks.map(row => row.entryId)).toEqual(branch.slice(cursor, end).map(row => row.id))
      expect(attempts()).toEqual([end - cursor])
      expect(page.indexPage).toEqual({ start: cursor, end, total: branch.length })
      const encoded = encodedHistoryIndexes.get(page)!.plain
      expect(JSON.parse(encoded)).toEqual(page)
      expect(encodeHistoryEnvelope(1, encoded).byteLength).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
      cursor = end
    }
    expect(register).toHaveBeenCalledOnce() // The final remainder also encodes once.
    expect((await read(0, 3)).indexPage.end).toBe(3)
    expect(attempts()).toEqual([3])
    expect((await read()).indexPage.end).toBe(chunk)
    expect(attempts()).toEqual([chunk])

    f.source.mockResolvedValue({ ...pinned, sourceRevision: 'sdk-source-2' })
    const refreshed = await f.first(null, null, target, undefined, true)
    register.mockClear()
    const freshIndex = requireIndex(await f.reader.index(f.indexParams(refreshed), () => {}))
    expect(freshIndex.sourceRevision).toBe('sdk-source-2')
    expect(register).toHaveBeenCalledOnce()
    expect(register.mock.results[0]?.type).toBe('return')
    expect(JSON.parse(encodedHistoryIndexes.get(freshIndex)!.plain)).toEqual(freshIndex)
  })

  it('keeps the frozen body and write-gated baseline after an index failure', async () => {
    const f = fixture([row('old', null), row('tail', 'old')])
    f.snapshot.contextEntries = f.snapshot.branch.slice(-1)
    const context = await f.first(null, null, target, undefined, true)
    const params = f.indexParams(context)
    await expect(f.reader.index({ ...params, cursor: 3 }, () => {})).rejects.toThrow('Native history unavailable')
    const complete = await f.next(context, { limit: null })
    expect(complete.transfer).toMatchObject({ baseRevision: null, prefix: 0, offset: 0, next: 2, done: true })
    expect(complete.page.entries.map(entry => entry.id)).toEqual(['old', 'tail'])
    expect(f.source).toHaveBeenCalledOnce()
    delivered(complete)
    expect((await f.first(complete.sourceRevision, null)).transfer).toMatchObject({ baseRevision: complete.sourceRevision, prefix: 2 })
  })

  it('indexes only allowed user snippets, including physical IDs through context overlays', async () => {
    const hidden = vi.fn(() => 'private fixture')
    const image = { type: 'image', mimeType: 'image/png' }
    Object.defineProperty(image, 'data', { get: hidden })
    const hiddenPart = { type: 'text', redacted: true }
    Object.defineProperty(hiddenPart, 'text', { get: hidden })
    const widget = row('widget', 'redacted', 'user', [{ type: 'text', text: 'x'.repeat(161) },
      { ...image, widgetKey: 'private widget' }])
    const redacted = row('redacted', 'image', 'user')
    Object.assign(redacted.message, { redacted: true })
    Object.defineProperty(redacted.message, 'content', { get: hidden })
    const cu = toolResult('cu', 'widget', 'cu-call', [])
    cu.message.toolName = 'read'
    Object.defineProperty(cu.message, 'content', { get: hidden })
    const assistant = row('assistant', 'cu', 'assistant')
    Object.defineProperty(assistant.message, 'content', { get: hidden })
    const replacement = row('u', null, 'user', [hiddenPart, { type: 'text', text: 'a\0' }, image,
      { type: 'text', text: 'b😀' }, { type: 'thinking', thinking: 'private thinking' }])
    const tail = row('tail', 'assistant', 'user', `${'t'.repeat(159)}😀ignored`)
    const f = fixture([row('u', null, 'user', 'old overlay text'), row('image', 'u', 'user', [image]),
      redacted, widget, cu, assistant, tail])
    f.source.mockResolvedValue({ ...f.snapshot, immutableEntries: true,
      contextEntries: [replacement, tail] as unknown as NativeHistorySourceSnapshot['branch'] })
    const context = await f.first(null, null, target, undefined, true)
    const index = requireIndex(await f.reader.index(f.indexParams(context), () => {}))
    expect(index.index.landmarks.map(({ entryId, entryIndex, snippet }) => [entryId, entryIndex, snippet])).toEqual([
      ['u', 0, 'a\uFFFD\nb😀'], ['image', 1, ''], ['redacted', 2, ''], ['widget', 3, ''], ['tail', 6, 't'.repeat(159)]
    ])
    expect(JSON.stringify(index)).not.toMatch(/private|old overlay text/)
    expect(hidden).not.toHaveBeenCalled()
    expect(f.source).toHaveBeenCalledOnce()
  })

  it('sends only physical summary boundaries and keeps SDK entries and user landmarks intact', async () => {
    const slot = (type: string, id: string, parentId: string) => ({ type, id, parentId, timestamp: header.timestamp })
    const compact = (id: string, parentId: string, summary: string, firstKeptEntryId: string, tokensBefore: number) => Object.freeze({
      ...slot('compaction', id, parentId), summary, firstKeptEntryId, tokensBefore, details: 'private compaction details'
    })
    const old = compact('old', 'user', 'model-only old summary', 'user', 0)
    const invalid = compact('invalid', old.id, 'model-only unusable summary', 'user', Number.MAX_SAFE_INTEGER + 1)
    const branchSummary = Object.freeze({ ...slot('branch_summary', 'branch-boundary', 'kept'),
      summary: 'model-only branch summary ' + '摘要😀'.repeat(8000), fromId: 'discarded', details: 'private branch details' })
    const active = compact('active', branchSummary.id, 'model-only active summary ' + '压缩上下文'.repeat(6000), invalid.id, 128_000)
    const originals = [old, invalid, branchSummary, active]
    const originalJson = JSON.stringify(originals)
    const userText = '上下文摘要'
    const f = fixture([row('user', null), old, invalid, row('kept', invalid.id, 'user', userText), branchSummary, active, row('tail', active.id)])
    const branch = Object.freeze(f.snapshot.branch)
    const pinned = Object.freeze({ ...f.snapshot, entries: Object.freeze(f.snapshot.entries), immutableEntries: true as const,
      contextEntries: Object.freeze([branch[5]!, ...branch.slice(2, 5), branch[6]!]) })
    f.source.mockResolvedValue(pinned)
    const context = await f.first(null, null, target, undefined, true)
    const index = requireIndex(await f.reader.index(f.indexParams(context), () => {}))
    const full = await f.next(context, { limit: null })
    expect(context.page).toMatchObject({ start: 0, end: 5, total: 5, leafId: 'tail' })
    expect(full.page).toMatchObject({ start: 0, end: 7, total: 7, leafId: 'tail' })
    expect(context.transfer?.total).toBe(7)
    expect(index.index.totalEntries).toBe(7)
    expect(index.index.landmarks.map(({ entryId, entryIndex, ordinal, snippet }) => [entryId, entryIndex, ordinal, snippet]))
      .toEqual([['user', 0, 1, 'user'], ['kept', 3, 2, userText], ['tail', 6, 3, 'tail']])
    for (const [result, membership] of [[context, pinned.contextEntries], [full, branch]] as const) {
      for (const entries of [result.page.entries, display(result).value.page.entries]) {
        expect(entries.map(entry => entry.id)).toEqual(membership.map(entry => entry.id))
        for (const original of originals) {
          if (!membership.some(entry => entry.id === original.id)) continue
          expect(entries.find(entry => entry.id === original.id)).toEqual(slot(original.type, original.id, original.parentId))
        }
        expect(entries.find(entry => entry.id === 'kept')?.message?.content).toEqual([{ type: 'text', text: userText }])
      }
      expect(encodedHistoryPages.get(result)!.plain).not.toMatch(/"(?:summary|firstKeptEntryId|tokensBefore|fromId|_pionDisplayTruncation)":|model-only |private /)
    }
    expect(JSON.stringify(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: index })))
      .not.toMatch(/"summary":|model-only /)
    for (const [i, position] of [1, 2, 4, 5].entries()) {
      expect(pinned.branch[position]).toBe(originals[i])
      expect(pinned.entries[position + 1]).toBe(originals[i])
    }
    expect(pinned.contextEntries[0]).toBe(active)
    expect(pinned.contextEntries[1]).toBe(invalid)
    expect(pinned.contextEntries[3]).toBe(branchSummary)
    expect(JSON.stringify(originals)).toBe(originalJson)
    expect(f.source).toHaveBeenCalledOnce()
    delivered(full)
    // Refreshing context membership alone leaves the full display unchanged.
    f.source.mockResolvedValue({ ...pinned, contextEntries: branch.slice(-1), sourceRevision: 'sdk-source-2' })
    const refreshed = await f.first(full.sourceRevision, null)
    expect(refreshed.transfer).toMatchObject({ prefix: 7, offset: 7, next: 7, done: true })
    expect(refreshed.page.entries).toEqual([])
  })

  it.each(['compaction', 'branch_summary'])('retains the tool boundary at a %s slot without summary text', async type => {
    const boundary = { type, id: 'boundary', parentId: 'assistant', timestamp: header.timestamp }
    const f = fixture([row('user', null), row('assistant', 'user', 'assistant', [toolCall('call')]),
      { ...boundary, summary: 'model-only summary' }, toolResult('result', 'boundary', 'call', [{ type: 'text', text: 'unlinked output' }])])
    f.snapshot.contextEntries = f.snapshot.branch
    const context = await f.first(null, null, target, undefined, true)
    const full = await f.next(context, { limit: null })
    const contextRows = display(context).value.page.entries
    const fullRows = display(full).value.page.entries
    expect(contextRows[3]).toEqual({ type: 'message', id: 'result', parentId: 'boundary', timestamp: header.timestamp })
    expect(fullRows[3]!.message).toEqual({ role: 'toolResult', toolCallId: 'call', isError: false, content: [] })
    for (const entries of [contextRows, fullRows]) {
      expect(entries[2]).toEqual(boundary)
      expect(entries[1]!.message.content).toEqual([{ type: 'toolCall', id: 'call', name: 'read' }])
    }
  })

  it('projects screened tool metadata only for real calls in the admitted context tail', async () => {
    const assistant = row('a', 'outside', 'assistant', [{ ...toolCall('read-id'), arguments: { path: 'note.txt' } },
      { type: 'thinking', thinking: 'private reasoning' }, { ...toolCall('redacted-id'), redacted: true }])
    const result = toolResult('r', assistant.id, 'read-id', [{ type: 'text', text: 'safe preview' }])
    const widget = toolResult('widget', result.id, 'redacted-id', [{ type: 'text', text: 'private widget payload', widgetKey: 'private key' }])
    const privateResult = toolResult('private-result', widget.id, 'redacted-id', [{ type: 'image', data: 'private image' }])
    Object.assign(privateResult.message, { toolName: 'read', private: true })
    const unknown = { type: 'custom_message', id: 'custom', parentId: privateResult.id, timestamp: header.timestamp,
      customType: 'unknown', display: true, content: 'private custom body' }
    const jpeg = vi.fn()
    const f = fixture([row('outside', null), assistant, result, widget, privateResult, unknown], { assertSelected: () => {}, jpeg })
    f.snapshot.contextEntries = f.snapshot.branch.slice(1)
    const first = await f.first(null, null, target, undefined, true)
    const entries = display(first).value.page.entries
    expect(entries[0]!.message.content).toEqual([{ type: 'toolCall', id: 'read-id', name: 'read',
      _pionToolInput: { version: 1, path: 'note.txt' } }])
    expect(entries[1]!.message).toMatchObject({ role: 'toolResult', toolCallId: 'read-id', toolName: 'read', isError: false, content: [],
      [NATIVE_TOOL_SUMMARY]: '输出已省略（1 段文本）', [NATIVE_TOOL_OUTPUT]: { version: 1, text: 'safe preview', omitted: false } })
    expect(entries.slice(2).every(entry => !entry.message)).toBe(true)
    expect(JSON.stringify(entries)).not.toMatch(/private |userEntryId|arguments|_pionFileChange|_pionToolImages/)
    expect(jpeg).not.toHaveBeenCalled()
    const wide = { ...assistant, message: { ...assistant.message, content: [...assistant.message.content as unknown[],
      ...Array.from({ length: 4 }, () => ({ type: 'text', text: '\u0001'.repeat(64 * 1024) }))] } }
    const g = fixture([wide, result])
    g.snapshot.contextEntries = g.snapshot.branch
    const tail = await g.first(null, null, target, undefined, true)
    expect(tail.page.start).toBe(1)
    expect(display(tail).value.page.entries).toEqual([{ type: 'message', id: result.id, parentId: assistant.id, timestamp: result.timestamp }])
    const background = await g.next(tail, { limit: null })
    expect(background.page.entries[0]!.id).toBe(assistant.id)
  })

  it('charges complete tool previews while packing full pages without repeating their text or losing rows', async () => {
    const text = 'fixture '.padEnd(16 * 1024, 'x')
    const branch: unknown[] = []
    for (let i = 0; i < 160; i++) {
      const user = row(`u-${i}`, i ? `r-${i - 1}` : null, 'user', text)
      const assistant = row(`a-${i}`, user.id, 'assistant', [toolCall(`call-${i}`)])
      branch.push(user, assistant, toolResult(`r-${i}`, assistant.id, `call-${i}`, [{ type: 'text', text }]))
    }
    const f = fixture(branch)
    const seen: string[] = [], outputs: string[] = []
    let page = await f.first(null, null)
    for (;;) {
      const encoded = encodedHistoryPages.get(page)!.plain
      expect(encodeHistoryEnvelope(Number.MAX_SAFE_INTEGER, encoded).byteLength).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
      const projected = JSON.parse(encoded) as NativeHistoryPageResponse
      seen.push(...projected.page.entries.map(entry => entry.id))
      for (const entry of projected.page.entries) {
        const output = entry.message?.[NATIVE_TOOL_OUTPUT] as { text: string } | undefined
        if (output) outputs.push(output.text)
      }
      if (page.transfer!.done) break
      page = await f.next(page, { limit: null })
    }
    expect(seen).toEqual(branch.map(entry => (entry as { id: string }).id))
    expect(outputs).toEqual(Array(160).fill(text))
    delivered(page)
    expect((await f.first(page.sourceRevision, null)).transfer).toMatchObject({ prefix: branch.length, done: true })
  })

  it('packs the actual escaped context tail and preserves ordinary text beyond 200 rows and 96 KiB', async () => {
    const text = 'x'.repeat(2048), dense = '\u0001😀'.repeat(4000)
    const entries = Array.from({ length: 600 }, (_, i) => row(`sdk-${i}`, i ? `sdk-${i - 1}` : null, 'user', text))
    const f = fixture(entries)
    const full = await f.first(null, null)
    expect(full.page.end).toBeGreaterThan(200)
    expect(full.transfer?.done).toBe(false)
    const wire = display(full).value.page.entries
    expect(wire.every(({ message }) => JSON.stringify(message.content) === JSON.stringify([{ type: 'text', text }]))).toBe(true)
    expect(Buffer.byteLength(encodedHistoryPages.get(full)!.plain)).toBeGreaterThan(1000 * 1024)

    const g = fixture(entries.slice(0, 100).map((entry, i) => ({ ...entry, message: { ...entry.message,
      content: i === 99 ? `😀${'x'.repeat(70 * 1024)}` : dense } })))
    g.snapshot.contextEntries = g.snapshot.branch
    const preview = await g.first(null, null, target, undefined, true)
    expect(preview.page.start).toBeGreaterThan(0)
    expect(preview.page.end).toBe(100)
    const encoded = encodedHistoryPages.get(preview)!.plain
    expect(encodeHistoryEnvelope(Number.MAX_SAFE_INTEGER, encoded).byteLength).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
    expect([...preview.page.entries].map(row => row.id)).toEqual(g.snapshot.branch.slice(preview.page.start).map(row => row.id))
    const last = (display(preview).value.page.entries.at(-1)!.message.content as Array<Record<string, unknown>>)[0]!
    expect(last).toEqual({ type: 'text', text: `😀${'x'.repeat(70 * 1024)}` })
  })

  it('defers generated-image placeholders and preserves full multipart text within its row', async () => {
    const name = 'oneiron_generate_image'
    const generated = toolResult('tool', 'assistant', 'job', [{ type: 'text', text: 'private generated result' }])
    Object.assign(generated.message, { toolName: name, details: { imageGeneration: { version: 2,
      provider: 'openai-codex', requestedModel: 'gpt-image-2', resolvedModel: null } } })
    const f = fixture([row('big', null, 'user', Array.from({ length: 5 }, () => ({ type: 'text', text: 'x'.repeat(64 * 1024) }))),
      row('assistant', 'big', 'assistant', [{ ...toolCall('job'), name }]), generated, row('tail', 'tool')], { assertSelected: () => {} })
    f.snapshot.contextEntries = f.snapshot.branch
    const preview = await f.first(null, null, target, undefined, true)
    expect(JSON.stringify(display(preview))).not.toContain(NATIVE_TOOL_IMAGES)
    const page = await f.next(preview, { limit: null })
    const rows = display(page).value.page.entries
    expect(rows[2]!.message[NATIVE_TOOL_IMAGES]).toEqual({ version: 1, kind: 'generated-unavailable', assistantEntryId: 'assistant' })
    expect(JSON.stringify(rows)).not.toContain('private generated result')
    expect((rows[0]!.message.content as unknown[])[4]).toEqual({ type: 'text', text: 'x'.repeat(64 * 1024) })
    expect(rows[3]!.message.content).toEqual([{ type: 'text', text: 'tail' }])
    delivered(page)
    expect((await f.first(page.sourceRevision, null)).transfer).toMatchObject({ baseRevision: page.sourceRevision, prefix: 4 })
  })

  it('uses edited context bodies and tool dependencies in both display and prefix comparisons', async () => {
    const user = row('u1', null), assistant = row('a1', user.id, 'assistant', [toolCall('original')])
    const result = toolResult('r1', assistant.id, 'replacement', [{ type: 'text', text: 'safe tool text' }])
    const f = fixture([user, assistant, result])
    const edit = (id: string) => ({ ...f.snapshot.branch[1]!, message: { ...assistant.message,
      content: [{ type: 'text', text: 'edited text' }, { ...toolCall(id), arguments: { path: 'note.txt' } }] } }) as NativeHistorySourceSnapshot['branch'][number]
    f.snapshot.contextEntries = [f.snapshot.branch[0]!, edit('replacement'), f.snapshot.branch[2]!]
    const preview = await f.first(null, null, target, undefined, true)
    const full = await f.next(preview, { limit: null })
    expect(display(full).value.page.entries[1]).toEqual(display(preview).value.page.entries[1])
    expect(display(full).value.page.entries[2]!.message[NATIVE_TOOL_OUTPUT]).toMatchObject({ text: 'safe tool text' })
    expect(assistant.message.content).toEqual([toolCall('original')])
    delivered(full)
    f.snapshot.contextEntries = [f.snapshot.branch[0]!, edit('another-call'), f.snapshot.branch[2]!]
    const changed = await f.first(full.sourceRevision, null)
    expect(changed.transfer).toMatchObject({ baseRevision: full.sourceRevision, prefix: 0, done: true })
    expect(display(changed).value.page.entries[2]!.message).not.toHaveProperty(NATIVE_TOOL_OUTPUT)
  })

  it.each(['unwritten', 'stale'])('keeps a delivered base after a refresh without context (%s)', async outcome => {
    const f = fixture([row('u1', null)])
    const original = await f.first(null, null, target, undefined, true)
    expect(original.context).toBeUndefined()
    delivered(original)
    f.snapshot.sourceRevision = 'failed-revision'
    f.snapshot.contextEntries = []
    let current = true
    const failed = await f.reader.page({ target, before: null, sourceRevision: null, limit: null, context: true,
      transfer: { snapshotId: null, offset: 0, baseRevision: null } }, () => {
      if (!current) throw new Error('stale scope')
    }) as NativeHistoryPageResponse
    expect(failed.context).toBeUndefined()
    historyPublications.get(failed)!.canReuse = false
    if (outcome === 'stale') {
      current = false
      delivered(failed)
    }
    const retry = await f.first(original.sourceRevision, null)
    expect(retry.transfer).toMatchObject({ baseRevision: original.sourceRevision, prefix: 1, done: true })
  })

  it('clones an unmarked injected source and completes contiguously through live appends', async () => {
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

  it.each(['success', 'failure'] as const)('waits for the last write callback before reusing a base (%s)', async mode => {
    const f = fixture([row('u1', null), row('u2', 'u1')])
    let finalPage!: NativeHistoryPageResponse
    const { output, peer, server, send, start, stop, close } = historyPipe(f.reader, page => {
      if (page.transfer!.done) finalPage = page
    })
    try {
      await start()
      const params = { target, before: null, sourceRevision: null, limit: 1 }
      await send(1, { ...params, transfer: { snapshotId: null, offset: 0, baseRevision: null } })
      const first = (await peer.next()).value as NativeHistoryPageResponse
      expect(first.transfer).toMatchObject({ next: 1, done: false })
      output.cork()
      await send(2, { ...params, sourceRevision: first.sourceRevision,
        transfer: { snapshotId: first.transfer!.snapshotId, offset: 1, baseRevision: null } })
      await vi.waitFor(() => { expect(output.writableLength).toBeGreaterThan(0) })
      expect(finalPage.transfer?.done).toBe(true)
      const publication = historyPublications.get(finalPage)!
      expect(publication.canReuse).toBe(true)
      expect(publication.reusable()).toBe(false)
      // Leave the queued candidate in place while asking for a new root.
      expect((await f.first(first.sourceRevision, 1)).transfer).toMatchObject({ baseRevision: null, prefix: 0, done: false })
      if (mode === 'success') {
        output.uncork()
        expect(await peer.next()).toMatchObject({ id: 2, ok: true })
        await vi.waitFor(() => { expect(publication.reusable()).toBe(true) })
        expect((await f.first(first.sourceRevision)).transfer).toMatchObject({ baseRevision: first.sourceRevision, prefix: 2, done: true })
        await stop()
      } else {
        output.destroy(new Error('synthetic final write failure'))
        await expect(server).rejects.toThrow()
        expect(publication.reusable()).toBe(false)
        expect((await f.first(first.sourceRevision)).transfer).toMatchObject({ baseRevision: null, prefix: 0, done: true })
      }
    } finally { await close() }
  })

  it('supports a zero suffix and starts a new user append at the exact common prefix', async () => {
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant')])
    const original = await f.first()
    delivered(original)
    const unchanged = await f.first(original.sourceRevision)
    expect(unchanged.page.entries).toEqual([])
    expect(unchanged.transfer).toMatchObject({ prefix: 2, offset: 2, next: 2, total: 2, done: true })
    delivered(unchanged)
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
    delivered(original)
    f.snapshot.branch[3] = row('a2', 'u2', 'assistant', 'corrected final') as NativeHistorySourceSnapshot['branch'][number]
    const changed = await f.first(original.sourceRevision)
    expect(changed.transfer).toMatchObject({ prefix: 2, offset: 2, total: 4 })
    expect(changed.page.entries[1]!.message!.content).toEqual([{ type: 'text', text: 'corrected final' }])
  })

  it('backtracks for a later timing receipt that changes an earlier user display', async () => {
    const f = fixture([row('u1', null), row('a1', 'u1', 'assistant')])
    const original = await f.first()
    delivered(original)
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
    delivered(original)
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
    delivered(original)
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
    expect(display.value.page.entries[0]!.message[NATIVE_TOOL_OUTPUT]).toMatchObject({ text: 'private original output' })
    expect(f.source).toHaveBeenCalledTimes(2)
  })

  it('compares the exact assistant object and resolved association while the raw result stays unchanged', () => {
    const branch = [row('u1', null), row('a1', 'u1', 'assistant', [toolCall('one'), toolCall('two')]),
      toolResult('r1', 'a1', 'one', []), toolResult('r2', 'r1', 'two', [])] as NativeHistorySourceSnapshot['branch']
    const tools = new Map(resolveHistoryTools(branch, branch))
    const link = tools.get('r2')!
    const fingerprints = (patch: Partial<HistoryToolLink> = {}) => {
      tools.set('r2', { ...link, ...patch })
      return historyTransferFingerprints(branch, new Map(), tools, new Set())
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
    delivered(original)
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
    delivered(continuation)
    const changed = await f.first(continuation.sourceRevision)
    expect(changed.sourceRevision).toBe(original.sourceRevision)
    expect(changed.transfer).toMatchObject({ prefix: 2, offset: 2, done: true })
    expect(JSON.stringify(display(changed))).not.toContain(NATIVE_TOOL_IMAGES)
  })

  it('pins text-only roots and cuts the comparison base on a fresh mode change in either direction', async () => {
    const image = { type: 'image', mimeType: 'image/jpeg', data: 'YWJj' }
    const f = fixture([row('u1', null), row('u2', 'u1', 'user', [image])])
    // Exercise mode changes against the exact same cached Snapshot object.
    f.source.mockResolvedValue({ ...f.snapshot, immutableEntries: true })
    const text = await f.first(null, 1)
    const media = { assertSelected: vi.fn() }
    const last = await f.next(text, {}, media)
    expect(JSON.stringify(display(last))).not.toContain(NATIVE_USER_IMAGES)
    expect(media.assertSelected).not.toHaveBeenCalled()
    delivered(last)
    const fresh = (images: Parameters<NativeHistoryReader['page']>[2]) => f.reader.page({ target, before: null,
      sourceRevision: null, limit: 200, transfer: { snapshotId: null, offset: 0, baseRevision: last.sourceRevision }
    }, () => {}, images) as Promise<NativeHistoryPageResponse>
    const selected = await fresh(media)
    expect(selected.transfer).toMatchObject({ baseRevision: null, prefix: 0, next: 2 })
    expect(display(selected).value.page.entries[1]!.message).toHaveProperty(NATIVE_USER_IMAGES)
    delivered(selected)
    const jpeg = vi.fn(async () => { throw new Error('no derivative') })
    const helper = await fresh({ ...media, jpeg })
    expect(helper.transfer).toMatchObject({ baseRevision: null, prefix: 0, next: 2 })
    delivered(helper)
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

  it('preserves an oversized row and commits its complete baseline after response chunks', async () => {
    // Each field fits the fixed text budget, but JSON escapes bring the row just under 1 MiB.
    const content = Array.from({ length: 3 }, () => ({ type: 'text', text: '\u0001'.repeat(58_000) }))
    const f = fixture([row('head', null), row('dense', 'head', 'user', content), row('tail', 'dense')])
    const matches = Array.from({ length: 16 }, (_, i) => row(`side-${i}-${'x'.repeat(480)}`, 'head'))
    f.snapshot.entries.push(...matches as NativeHistorySourceSnapshot['entries'])
    const probes = matches.map(({ id }) => `sdk:${id}`)
    const original = await f.first(null, null, target, [])
    const bytes = encodeHistoryEnvelope(Number.MAX_SAFE_INTEGER, encodedHistoryPages.get(original)!.plain).byteLength
    expect(bytes).toBeGreaterThan(AGENT_FRAME_BYTES - 5 * 1024)
    expect(bytes).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
    expect(display(original).value.page.entries[1]!.message.content).toEqual(content)
    delivered(original)

    let projected!: NativeHistoryPageResponse
    const { peer, send, start, stop, close } = historyPipe(f.reader, page => { projected = page })
    const params = { target, before: null, sourceRevision: null, limit: null, liveProbes: probes }
    const receive = async (id: number, request: NativeHistoryPageParams) => {
      await send(id, request)
      let response = await peer.next()
      if (response.kind === 'response-chunk') {
        let data = '', sequence = 0
        for (;;) {
          expect(response).toMatchObject({ kind: 'response-chunk', id, sequence: sequence++ })
          data += response.data
          if (response.done) break
          response = await peer.next()
        }
        response = JSON.parse(data)
      }
      expect(response).toMatchObject({ id, ok: true })
      return response.value as NativeHistoryPageResponse
    }
    const continuation = (page: NativeHistoryPageResponse, limit: number | null, liveProbes: string[]) => ({
      ...params, sourceRevision: page.sourceRevision, limit, liveProbes,
      transfer: { snapshotId: page.transfer!.snapshotId, offset: page.transfer!.next, baseRevision: null }
    })
    try {
      await start()
      const first = await receive(1, { ...params, transfer: { snapshotId: null, offset: 0, baseRevision: null } })
      expect(first.transfer).toMatchObject({ next: 1, done: false })
      expect(historyPublications.get(projected)!.canReuse).toBe(true) // The deferred row has yet to be sent.
      const middle = await receive(2, continuation(first, 1, probes))
      expect(middle.liveMatches).toEqual(matches.map(({ id }) => ({ entryId: id, position: null })))
      expect(middle.page.entries[0]).toMatchObject({ type: 'message', id: 'dense', message: { content } })
      const last = await receive(3, continuation(middle, null, []))
      expect(last.sourceRevision).toBe(original.sourceRevision)
      expect(last.transfer?.done).toBe(true)
      expect(last.page.entries.map(({ id }) => id)).toEqual(['tail'])
      const fresh = await receive(4, { ...params, liveProbes: [],
        transfer: { snapshotId: null, offset: 0, baseRevision: last.sourceRevision } })
      expect(fresh.transfer).toMatchObject({ baseRevision: last.sourceRevision, prefix: 3, done: true })
      expect(fresh.page.entries).toEqual([])
      await stop()
    } finally { await close() }
  })

  it.each([false, true])('carries a full image receipt across frames with selection authority (transfer=%s)', async transfer => {
    const jpg = { type: 'image', mimeType: 'image/jpeg', data: Buffer.from('private image').toString('base64') }
    const png = await encodeNativePreviewPng({ width: 512, height: 512, rgba: new Uint8Array(512 * 512 * 4) }, 0)
    const image = row('photo', null, 'user', [jpg])
    const f = fixture(transfer ? [image, row('next', 'photo')] : [image])
    let selected = true, original!: NativeHistoryPageResponse
    const jpeg = vi.fn(async () => png)
    const { send, peer, start, stop, close } = historyPipe(f.reader, page => { original = page },
      { assertSelected: () => { if (!selected) throw new Error('retired') }, jpeg })
    try {
      await start()
      await send(1, { target, before: null, sourceRevision: null, limit: 2,
        ...(transfer && { transfer: { snapshotId: null, offset: 0, baseRevision: null } }) })
      let data = '', sequence = 0
      for (;;) {
        const frame = await peer.next()
        expect(frame).toMatchObject({ kind: 'response-chunk', id: 1, sequence: sequence++ })
        data += frame.data
        if (frame.done) break
      }
      expect(sequence).toBeGreaterThan(1)
      const { entries, end } = JSON.parse(data).value.page
      expect(end).toBe(1)
      expect(entries[0].message[NATIVE_USER_IMAGES].items[0].thumbnail.data).toBe(Buffer.from(png).toString('base64'))
      expect(jpeg).toHaveBeenCalledOnce()
      selected = false
      expect(JSON.stringify(display(original))).not.toContain(NATIVE_USER_IMAGES)
      await stop()
    } finally { await close() }
  })

  it.each([false, true])('ends only the retired image response between physical writes (transfer=%s)', async transfer => {
    const image = row('photo', null, 'user', [{ type: 'image', mimeType: 'image/jpeg', data: 'YWJj' }])
    const f = fixture([image])
    const png = await encodeNativePreviewPng({ width: 512, height: 512, rgba: new Uint8Array(512 * 512 * 4) }, 0)
    let selected = true
    const { send, peer, output, start, stop, close } = historyPipe(f.reader, undefined,
      { assertSelected: () => { if (!selected) throw new Error('retired') }, jpeg: async () => png })
    const request = { target, before: null, sourceRevision: null, limit: 1,
      ...(transfer && { transfer: { snapshotId: null, offset: 0, baseRevision: null } }) }
    try {
      await start()
      const write = output.write.bind(output)
      vi.spyOn(output, 'write').mockImplementationOnce(((bytes: Uint8Array, callback: (error?: Error | null) => void) =>
        write(bytes, error => { selected = false; callback(error) })) as typeof output.write)
      await send(1, request)
      expect(await peer.next()).toMatchObject({ kind: 'response-chunk', id: 1, sequence: 0, done: false })
      expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: 'operation-failed' })
      selected = true
      f.snapshot.branch = []
      f.snapshot.entries = [header] as typeof f.snapshot.entries
      f.snapshot.leafId = null
      f.snapshot.sourceRevision = 'sdk-source-2'
      await send(2, request)
      expect(await peer.next()).toMatchObject({ kind: 'response', id: 2, ok: true, value: { page: { entries: [] } } })
      await stop()
    } finally { await close() }
  })

  it('only derives thumbnails for rows admitted by the byte packer', async () => {
    const ids = Array.from({ length: 40 }, (_, i) => `slot-${i}`)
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
      return row(id, parent, 'user', i < 19 ? 'a'.repeat(64 * 1024) : 'note')
    })
    const blue = await encodeNativePreviewPng(raster(10)), red = await encodeNativePreviewPng(raster(200))
    const thumbnail = (bytes: Uint8Array) => ({ mimeType: 'image/png', width: 1, height: 1, data: Buffer.from(bytes).toString('base64') })
    let selected = true
    const helper = vi.fn(async (bytes: Uint8Array) => Buffer.from(bytes).toString('base64') === jpg.data ? red : blue)
    const f = fixture(branch, { assertSelected: () => { if (!selected) throw new Error('retired') }, jpeg: helper })
    const sources = () => helper.mock.calls.map(([bytes]) => Buffer.from(bytes).toString('base64'))
    const first = await f.first(null, null)
    expect(first.transfer).toMatchObject({ offset: 0, done: false })
    expect(first.page.end).toBeLessThan(19)
    expect(first.page.entries.map(entry => entry.id)).toEqual(ids.slice(0, first.page.end))
    // Only admitted rows are decoded; each real image remains eligible.
    expect(sources()).toEqual([jpg.data, jpg.data, png.data])
    expect(display(first).value.page.entries[0]!.message[NATIVE_USER_IMAGES]).toEqual({ version: 1, omitted: 0,
      items: [{ partIndex: 1, thumbnail: thumbnail(red) }, { partIndex: 2, thumbnail: thumbnail(red) }, { partIndex: 3, thumbnail: thumbnail(blue) }] })

    // Service dispatch captures fresh guard/helper closures for each request.
    const continuationMedia = { assertSelected: () => {}, jpeg: (bytes: Uint8Array) => helper(bytes) }
    const last = await f.next(first, { limit: null }, continuationMedia)
    expect(last.transfer).toMatchObject({ offset: first.page.end, next: 40, done: true })
    expect(last.page.entries.map(entry => entry.id)).toEqual(ids.slice(first.page.end))
    expect(sources().slice(3)).toEqual(Array(6).fill(png.data))
    const entries = display(last).value.page.entries.slice(20 - first.page.end)
    const inline = { version: 1, kind: 'inline', assistantEntryId: ids[19] }
    expect(entries[0]!.message[NATIVE_TOOL_IMAGES]).toEqual({ ...inline, omitted: 0,
      items: [1, 2, 3, 4, 5].map(partIndex => ({ partIndex, thumbnail: thumbnail(blue) })) })
    expect(entries[1]!.message[NATIVE_TOOL_IMAGES]).toEqual({ ...inline, omitted: 0, items: [{ partIndex: 0, thumbnail: thumbnail(blue) }] })
    expect(JSON.stringify(entries)).not.toContain(png.data)

    // A fresh transfer with the same source and revision earns each derivative again.
    const fresh = await f.first(null, null)
    expect(sources().slice(9)).toEqual([jpg.data, jpg.data, png.data])
    selected = false
    expect(JSON.stringify(display(first))).not.toContain(NATIVE_USER_IMAGES)
    expect(JSON.stringify(display(last))).not.toContain(NATIVE_TOOL_IMAGES)
    await expect(f.next(fresh, {}, continuationMedia)).rejects.toThrow()
    expect(helper).toHaveBeenCalledTimes(12)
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
    delivered(next)
    const fresh = await f.first(next.sourceRevision, 1, target, [])
    expect(fresh.liveMatches).toEqual([{ entryId: 'u1', inputId: 'rt:message:changed', position: 0 }])
  })

  it('applies selected edits and ignores discarded-branch edits in image projection and prefix comparison', async () => {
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
    delivered(original)
    const serialized = display(original)
    expect(serialized.split(NATIVE_USER_IMAGES)).toHaveLength(3)
    expect(serialized).not.toContain(data)
    f.snapshot.entries.push(edit)
    f.snapshot.branch.push(edit)
    f.snapshot.leafId = edit.id
    const edited = await first(original.sourceRevision)
    expect(edited.transfer!.prefix).toBe(1)
    expect(display(edited)).not.toContain(NATIVE_USER_IMAGES)
    delivered(edited)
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

  it('late A continuation preserves B active offset and completed comparison base', async () => {
    const f = fixture([row('u1', null), row('u2', 'u1'), row('u3', 'u2')])
    const b = { ...target, sessionPath: '/sdk-owned/b.jsonl', selectionRevision: 2 }
    const aFirst = await f.first(null, 1)
    const bFirst = await f.first(null, 1, b)
    await expect(f.next(aFirst)).rejects.toThrow()
    const bLast = await f.next(bFirst)
    expect(bLast.page.entries.map(entry => entry.id)).toEqual(['u2', 'u3'])
    delivered(bLast)
    await expect(f.next(aFirst)).rejects.toThrow()
    expect((await f.first(bLast.sourceRevision, 1, b)).transfer).toMatchObject({ prefix: 3, done: true })
  })

  it('checks selection before starting source work and after await, without clearing a newer root', async () => {
    const branch = [row('u1', null), row('u2', 'u1')]
    const b = { ...target, sessionPath: '/sdk-owned/b.jsonl', selectionRevision: 2 }
    const snapshot = { sessionId: target.sessionId, entries: [header, ...branch], branch,
      leafId: 'u2', sourceRevision: 'sdk-source' } as NativeHistorySourceSnapshot
    let release!: () => void
    let entered!: () => void
    const started = new Promise<void>(resolve => { entered = resolve })
    const slow = new Promise<void>(resolve => { release = resolve })
    let active = target.selectionRevision
    const assertSelected = (selected: typeof target) => () => {
      if (active !== selected.selectionRevision) throw new Error('selection retired')
    }
    const source = vi.fn(async (path: string, check: () => void) => {
      check()
      if (path === target.sessionPath) { entered(); await slow }
      // Return even if the injected source doesn't cooperate after its await.
      return snapshot
    })
    const reader = new NativeHistoryReader('/unused', source)
    readers.push(reader)
    const first = (selected: typeof target) => reader.page({ target: selected, before: null, sourceRevision: null, limit: 1,
      transfer: { snapshotId: null, offset: 0, baseRevision: null } }, () => {}, { assertSelected: assertSelected(selected) })
    try {
      const a = first(target)
      const stale = expect(a).rejects.toThrow()
      await started
      active = b.selectionRevision
      const bFirst = await first(b) as NativeHistoryPageResponse
      await expect(first(target)).rejects.toThrow()
      expect(source).toHaveBeenCalledTimes(2)
      release()
      await stale
      const last = await reader.page({ target: b, before: null, sourceRevision: bFirst.sourceRevision, limit: 1,
        transfer: { snapshotId: bFirst.transfer!.snapshotId, offset: 1, baseRevision: null } }, () => {}, {
        assertSelected: assertSelected(b)
      }) as NativeHistoryPageResponse
      expect(last.transfer).toMatchObject({ next: 2, done: true })
    } finally { release() }
  })

  it('falls back to full transfer for unknown bases and retires prior selection snapshots', async () => {
    const f = fixture([row('u1', null), row('u2', 'u1')])
    const completed = await f.first()
    delivered(completed)
    expect((await f.first('missing-base')).transfer!.prefix).toBe(0)
    const active = await f.first(completed.sourceRevision, 1, { ...target, selectionRevision: 2 })
    expect(active.transfer!.prefix).toBe(0)
    await expect(f.next(active, { target })).rejects.toThrow()
    const restarted = await f.first(completed.sourceRevision)
    expect(restarted.transfer!.prefix).toBe(0)
  })
})
