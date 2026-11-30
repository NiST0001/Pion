import { afterEach, describe, expect, it, vi } from 'vitest'
import { NativeHistoryReader, NATIVE_HISTORY_RESPONSE_BYTES, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import type { NativeHistoryPageParams, NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'
import { NATIVE_FILE_CHANGE } from '../../../../src/shared/desktop-protocol/native-file-change'

const target = { cwd: '/workspace', sessionPath: '/sdk-owned/v1.jsonl', sessionId: 'sdk-session', selectionRevision: 1 }
const header = { type: 'session', version: 3, cwd: target.cwd, id: target.sessionId, timestamp: '2026-01-01T00:00:00.000Z' }
const row = (id: string, parentId: string | null, role = 'user', content: unknown = id) => ({
  type: 'message', id, parentId, timestamp: header.timestamp, message: { role, content, timestamp: 1767225601000 }
})
const readers: NativeHistoryReader[] = []
afterEach(async () => { await Promise.all(readers.splice(0).map(reader => reader.shutdown())) })
function fixture(branch: unknown[], revision = 'sdk-source-1') {
  const snapshot = { sessionId: target.sessionId, entries: [header, ...branch], branch,
    leafId: (branch.at(-1) as { id: string } | undefined)?.id ?? null, sourceRevision: revision } as NativeHistorySourceSnapshot
  const source = vi.fn(async () => snapshot)
  const reader = new NativeHistoryReader('/unused-injected-sdk-root', source)
  readers.push(reader)
  const first = (baseRevision: string | null = null, limit = 200, selected = target) => reader.page({
    target: selected, before: null, sourceRevision: null, limit,
    transfer: { snapshotId: null, offset: 0, baseRevision }
  }, () => {}) as Promise<NativeHistoryPageResponse>
  const next = (response: NativeHistoryPageResponse, patch: Partial<NativeHistoryPageParams> = {}) => reader.page({
    target: response.target, before: null, sourceRevision: response.sourceRevision, limit: 200,
    transfer: { snapshotId: response.transfer!.snapshotId, offset: response.transfer!.next,
      baseRevision: response.transfer!.baseRevision }, ...patch
  }, () => {}) as Promise<NativeHistoryPageResponse>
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

  it('invalidates earlier tool-derived projections when a later duplicate result removes their receipt', async () => {
    const assistant = row('a1', 'u1', 'assistant', [{ type: 'toolCall', id: 'call', name: 'write',
      arguments: { path: 'note.txt', content: 'line' } }])
    const result = { ...row('r1', 'a1', 'toolResult'), message: { role: 'toolResult', toolCallId: 'call',
      toolName: 'write', isError: false, content: [{ type: 'text', text: 'private' }] } }
    const f = fixture([row('u1', null), assistant, result])
    const original = await f.first()
    const duplicate = { ...result, id: 'r2', parentId: 'r1' }
    f.snapshot.branch.push(duplicate as NativeHistorySourceSnapshot['branch'][number])
    f.snapshot.entries.push(duplicate as NativeHistorySourceSnapshot['entries'][number])
    f.snapshot.sourceRevision = 'duplicate-result-source'
    const changed = await f.first(original.sourceRevision)
    expect(changed.transfer!.prefix).toBe(0)
    const projected = JSON.stringify(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: changed }, 'session.history.page'))
    expect(projected).not.toContain(NATIVE_FILE_CHANGE)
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

  it('shrinks only the forward end by actual G1 budget and skips no physical metadata slots', async () => {
    const ids = Array.from({ length: 210 }, (_, i) => `${'\u0001'.repeat(490)}-${i}`)
    const f = fixture(ids.map((id, i) => row(id, i ? ids[i - 1]! : null)))
    let page = await f.first()
    expect(page.page.start).toBe(0)
    expect(page.page.end).toBeLessThan(200)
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
