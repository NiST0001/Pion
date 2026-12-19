import { afterEach, describe, expect, it, vi } from 'vitest'
import { constants } from 'node:fs'
import * as fs from 'node:fs/promises'
import type { FileHandle } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, join, resolve } from 'node:path'
import { sessionDiscoveryDirectory } from '../../../../src/main/agent/session-discovery'
import { NativeHistoryReader, NATIVE_HISTORY_RESPONSE_BYTES, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { encodedHistoryPages } from '../../../../src/host/native/conversation/history-transfer'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { NATIVE_FILE_CHANGE } from '../../../../src/shared/desktop-protocol/native-file-change'
import type {
  NativeHistoryIndexResponse, NativeHistoryPageResponse, NativeHistoryResponses
} from '../../../../src/shared/desktop-protocol/native-history'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'
import * as turnProjection from '../../../../src/host/native/conversation/history-branch'
import * as toolProjection from '../../../../src/host/native/conversation/history-file-changes'

// No SDK client/factory/runtime is loaded by this focused reader suite. Capture
// the public inMemory boundary and emulate only getBranch's parent walk.
const memory = vi.hoisted(() => vi.fn((_cwd: string, _options: unknown, entries: Record<string, any>[]) => {
  const tree = entries.slice(1)
  const byId = new Map(tree.map(entry => [entry.id, entry]))
  const branch: Record<string, any>[] = []
  let node = tree.at(-1)
  while (node) { branch.unshift(node); node = byId.get(node.parentId) }
  return { getLeafId: () => tree.at(-1)?.id ?? null, getBranch: () => branch }
}))
vi.mock('@earendil-works/pi-coding-agent', () => ({
  SessionManager: { inMemory: memory },
  parseSessionEntries: (raw: string) => raw.split('\n').filter(line => line.trim()).flatMap(line => {
    try { return [JSON.parse(line)] } catch { return [] }
  })
}))
vi.mock('node:fs/promises', async importOriginal => {
  const original = await importOriginal<typeof import('node:fs/promises')>()
  return { ...original, open: vi.fn(original.open), lstat: vi.fn(original.lstat) }
})
const actualFs = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
const roots: string[] = []
const readers: NativeHistoryReader[] = []
const leakedForCleanup: FileHandle[] = []
const header = { type: 'session', version: 3, id: 'session-real', timestamp: '2026-01-01T00:00:00.000Z', cwd: resolve('/workspace') }
const isHistoryFile = (path: unknown) => basename(String(path)) === 'history.jsonl'
const directoryLink = process.platform === 'win32' ? 'junction' : 'dir'
const entry = (id: string, parentId: string | null, role = 'user', content: unknown = id) => ({
  type: 'message', id, parentId, timestamp: '2026-01-01T00:00:01.000Z',
  message: { role, content, timestamp: 1767225601000.5, usage: { cost: { total: 0.0123 } }, source: 'private' }
})
async function fixture(lines: unknown[] = [header, entry('u1', null)]) {
  const root = await fs.realpath(await fs.mkdtemp(join(tmpdir(), 'pion-native-history-')))
  roots.push(root)
  const bucket = sessionDiscoveryDirectory(header.cwd, root)
  await fs.mkdir(bucket, { recursive: true })
  const path = join(bucket, 'history.jsonl')
  await fs.writeFile(path, lines.map(line => JSON.stringify(line)).join('\n'))
  const reader = new NativeHistoryReader(root)
  readers.push(reader)
  const target = { cwd: header.cwd, sessionPath: path, sessionId: header.id, selectionRevision: 1 }
  const params = { target, before: null, limit: 200, sourceRevision: null }
  return { root, bucket, path, reader, target, params }
}

function requireHistoryPage(response: NativeHistoryResponses['session.history.page']): NativeHistoryPageResponse {
  if (!('page' in response)) throw new Error('Expected a native history page')
  return response
}

function requireHistoryIndex(response: NativeHistoryResponses['session.history.index']): NativeHistoryIndexResponse {
  if ('sourceInvalidated' in response) throw new Error('Expected a native history index, got sourceInvalidated')
  return response
}

const deferred = () => {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}
afterEach(async () => {
  vi.mocked(fs.open).mockImplementation(actualFs.open)
  vi.mocked(fs.lstat).mockImplementation(actualFs.lstat)
  await Promise.allSettled(readers.splice(0).map(reader => reader.shutdown()))
  for (const handle of leakedForCleanup.splice(0)) await handle.close()
  for (const root of roots.splice(0)) await fs.rm(root, { recursive: true, force: true })
  memory.mockClear()
})

describe('NativeHistoryReader ordinary Node source', () => {
  it('includes linked ask-user answers in the initial window, including saved legacy calls', async () => {
    const question = '选择平台？'
    const answer = 'Linux\n' + '完整🙂'.repeat(3000)
    const messages = [
      { role: 'user', content: '开始' },
      { role: 'assistant', content: [{ type: 'toolCall', id: 'q1', name: 'oneiron_ask_user', arguments: { question, options: ['Linux', '未选择'] } }] },
      { role: 'toolResult', toolCallId: 'q1', toolName: 'oneiron_ask_user', isError: false,
        content: [{ type: 'text', text: JSON.stringify({ question, answer }) }], details: { status: 'answered', question, answer, extra: 'drop-me' } },
      { role: 'assistant', content: [{ type: 'toolCall', id: 'q2', name: 'pion_ask_user', arguments: { question } }] },
      { role: 'toolResult', toolCallId: 'q2', toolName: 'pion_ask_user', isError: false,
        content: [{ type: 'text', text: JSON.stringify({ question, answer: 'macOS' }) }] }
    ]
    const branch = messages.map((message, i) => ({ type: 'message', id: 'id' + i, parentId: i ? 'id' + (i - 1) : null,
      timestamp: header.timestamp, message: { ...message, timestamp: i } })) as unknown as NativeHistorySourceSnapshot['branch']
    const reader = new NativeHistoryReader('/unused', async () => ({ sessionId: header.id, entries: branch, branch,
      leafId: 'id4', sourceRevision: 'qa', immutableEntries: true as const }))
    readers.push(reader)
    const page = requireHistoryPage(await reader.page({ target, windowed: true, before: null, limit: 80, sourceRevision: null },
      () => {}, { assertSelected() {} }))
    const encoded = encodedHistoryPages.get(page)!.plain
    const rows = JSON.parse(encoded).page.entries
    expect(rows[1].message.content[0]._pionToolInput.parameters).toBe(question)
    expect(rows[2].message._pionToolOutput).toEqual({ version: 1, text: answer, omitted: false })
    expect(rows[3].message.content[0]).toMatchObject({ name: 'pion_ask_user', _pionToolInput: { parameters: question } })
    expect(rows[4].message._pionToolOutput.text).toBe('macOS')
    expect(encoded).not.toMatch(/drop-me|未选择|details/)
  })

  it('defers full ancestry, tool output and tool pixels until their window or disclosure is requested', async () => {
    const image = Buffer.from(await encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.of(7, 6, 5, 255) })).toString('base64')
    const output = 'tool-output-'.repeat(100000)
    const rows = [
      { role: 'user', content: 'question' },
      { role: 'assistant', content: ['txt', 'img'].map(id => ({ type: 'toolCall', id, name: 'read', arguments: { path: 'file', offset: 25, limit: 10, hidden: 'drop-me' } })) },
      { role: 'toolResult', toolCallId: 'txt', toolName: 'read', isError: false, content: [{ type: 'text', text: output }] },
      { role: 'toolResult', toolCallId: 'img', toolName: 'read', isError: false, content: [{ type: 'image', mimeType: 'image/png', data: image }] }
    ].map((message, i) => ({ type: 'message', id: 'id' + i, parentId: i ? 'id' + (i - 1) : null,
      timestamp: header.timestamp, message: { ...message, timestamp: i } })) as unknown as NativeHistorySourceSnapshot['branch']
    const snapshot = { sessionId: header.id, entries: rows, branch: rows, contextEntries: rows, leafId: 'id3',
      sourceRevision: 'tools', immutableEntries: true as const }
    const reader = new NativeHistoryReader('/unused', async () => snapshot)
    readers.push(reader)
    const target = { cwd: header.cwd, sessionPath: '/sdk/log', sessionId: header.id, selectionRevision: 1 }
    const params = { target, windowed: true as const, before: null, limit: 80, sourceRevision: null }
    const read = async (p: Parameters<NativeHistoryReader['page']>[0]) => {
      const page = requireHistoryPage(await reader.page(p, () => {}, { assertSelected() {} }))
      const encoded = encodedHistoryPages.get(page)!
      return JSON.parse(encoded.withImages ?? encoded.plain).page.entries
    }
    const ancestry = vi.spyOn(turnProjection, 'scanHistoryBranch')
    const tools = vi.spyOn(toolProjection, 'scanHistoryTools')
    try {
      const first = await read({ ...params, windowPreview: true, windowKeys: [] })
      expect(first[0].message.content[0].text).toBe('question')
      expect(ancestry).not.toHaveBeenCalled()
      expect(tools).not.toHaveBeenCalled()
      const window = await read(params)
      for (const rows of [first, window]) {
        expect(rows[1].message.content[0]._pionToolInput).toEqual({
          version: 1, path: 'file', parameters: '起始行 25 · 上限 10'
        })
        expect(JSON.stringify(rows)).not.toContain('drop-me')
      }
      expect(window[2].message._pionToolOutput).toBeUndefined()
      expect(window[2].message._pionToolSummary).toBe('输出已省略（1 段文本）')
      expect(window[3].message._pionToolImages.items[0].thumbnail).toBeNull()
      expect(JSON.stringify(window).length).toBeLessThan(2000)
      const detail = { ...params, sourceRevision: 'tools', limit: 1 }
      const text = await read({ ...detail, toolResult: 'id2' })
      expect(text).toHaveLength(1)
      expect(text[0].message._pionToolOutput.text).toBe(output)
      const pixels = await read({ ...detail, toolResult: 'id3' })
      expect(pixels[0].message._pionToolImages.items[0].thumbnail.width).toBe(1)
      expect(tools).toHaveBeenCalledTimes(1)
    } finally { tools.mockRestore(); ancestry.mockRestore() }
  })

  const target = { cwd: '/workspace', sessionPath: '/ordinary-sdk-alias/v1.jsonl', sessionId: 'session-real', selectionRevision: 1 }
  const snapshot = (): NativeHistorySourceSnapshot => ({
    sessionId: 'session-real', sourceRevision: 'cached-manager-signature', leafId: 'sdk-assigned-v1-user',
    // The SDK selected branch is authoritative; unrelated tree slots are local.
    entries: [header, entry('unrelated-slot', 'absent-parent'), entry('sdk-assigned-v1-user', null)] as NativeHistorySourceSnapshot['entries'],
    branch: [entry('sdk-assigned-v1-user', null)] as NativeHistorySourceSnapshot['branch']
  })

  it('confirms a reselected window with live evidence and only projects a page for a changed source', async () => {
    const source = snapshot()
    const reader = new NativeHistoryReader('/unused', async () => source)
    readers.push(reader)
    const params = { target, windowed: true as const, before: null, limit: 80, sourceRevision: null,
      anchorEntryId: source.leafId!, cachedRevision: source.sourceRevision }
    reader.selectSdkSource(target)
    expect(await reader.page(params, () => {})).toEqual({ target, sourceRevision: source.sourceRevision,
      retainedWindow: { total: 1, leafId: source.leafId } })
    expect(await reader.page({ ...params, liveProbes: ['sdk:' + source.leafId] }, () => {}))
      .toMatchObject({ retainedWindow: { total: 1 }, liveMatches: [{ entryId: source.leafId, position: 0 }] })
    const page = requireHistoryPage(await reader.page({ ...params, cachedRevision: 'previous' }, () => {}))
    expect(page.page.entries.map(row => row.id)).toEqual([source.leafId])
    await expect(reader.page(params, () => { throw new Error('retired') })).rejects.toThrow()
  })

  it('reuses immutable indexes across A → B → A after checking the source, with fresh selection receipts', async () => {
    const a = { ...snapshot(), immutableEntries: true as const }
    const b = { ...a, sessionId: 'b' }
    const other = { ...target, sessionPath: '/other.jsonl', sessionId: 'b', selectionRevision: 2 }
    const back = { ...target, selectionRevision: 3 }
    const source = vi.fn(async (path: string) => path === target.sessionPath ? a : b)
    const reader = new NativeHistoryReader('/unused', source)
    readers.push(reader)
    const ancestry = vi.spyOn(turnProjection, 'scanHistoryBranch')
    const tools = vi.spyOn(toolProjection, 'scanHistoryTools')
    const read = (selection: typeof target, cachedRevision?: string) => {
      reader.selectSdkSource(selection)
      return reader.page({ target: selection, windowed: true, before: null, limit: 80, sourceRevision: null,
        liveProbes: ['sdk:' + a.leafId], cachedRevision }, () => {})
    }
    try {
      await read(target)
      await read(other)
      expect(await read(back, a.sourceRevision)).toMatchObject({ target: back, retainedWindow: { total: 1 },
        liveMatches: [{ entryId: a.leafId, position: 0 }] })
      await read(back)
      expect(source).toHaveBeenCalledTimes(4)
      expect(ancestry).toHaveBeenCalledTimes(2)
      expect(tools).toHaveBeenCalledTimes(2)
      source.mockResolvedValueOnce({ ...a, sourceRevision: 'changed' })
      expect(await read(back, a.sourceRevision)).toMatchObject({ sourceRevision: 'changed', page: { total: 1 } })
      expect(ancestry).toHaveBeenCalledTimes(3)
      expect(tools).toHaveBeenCalledTimes(3)
    } finally { ancestry.mockRestore(); tools.mockRestore() }
  })

  it('keeps the visible SDK row through a tool-only wait and still reaches the new tail', async () => {
    const rows = [entry('question', null), entry('reply', 'question', 'assistant', 'Working on it')]
    for (let n = 0; n < 41; ++n) {
      rows.push(entry(`call${n}`, rows.at(-1)!.id, 'assistant', [{ type: 'toolCall', id: `read${n}`, name: 'read', arguments: {} }]))
      const result = entry(`result${n}`, `call${n}`, 'toolResult', [])
      Object.assign(result.message, { toolCallId: `read${n}`, toolName: 'read', isError: false })
      rows.push(result)
    }
    let branch = rows.slice(0, 80) as unknown as NativeHistorySourceSnapshot['branch']
    const reader = new NativeHistoryReader('/unused', async () => ({
      sessionId: target.sessionId, entries: branch, branch, leafId: branch.at(-1)!.id, sourceRevision: String(branch.length)
    }))
    readers.push(reader)
    const params = { target, windowed: true as const, before: null, limit: 80, sourceRevision: null, windowKeys: [] }
    const first = requireHistoryPage(await reader.page(params, () => {}))
    expect(first.page.start).toBe(0)
    branch = rows as unknown as NativeHistorySourceSnapshot['branch']
    const refresh = { ...params, tailFromEntryId: 'question', windowKeys: first.rowKeys!.map(key => key!) }
    const next = requireHistoryPage(await reader.page(refresh, () => {}))
    expect([next.page.start, next.page.end]).toEqual([0, rows.length])
    expect(next.rowKeys!.slice(0, 2)).toEqual(first.rowKeys!.slice(0, 2))
    expect(next.page.entries.map(row => row.id)).toEqual(['call39', 'result39', 'call40', 'result40'])
    const missing = requireHistoryPage(await reader.page({ ...refresh, tailFromEntryId: 'other-branch' }, () => {}))
    expect(missing.page.start).toBe(rows.length - params.limit)

    // In manual reading, the two replies share one screen. Keep the second
    // one across the tool run, without pulling in the rest of the branch.
    const done = entry('done', 'result40', 'assistant', 'Done')
    branch = [...rows, done, entry('next', 'done')] as unknown as NativeHistorySourceSnapshot['branch']
    const manual = { ...params, anchorEntryId: 'reply', throughEntryId: 'done' }
    const reading = requireHistoryPage(await reader.page(manual, () => {}))
    expect([reading.page.start, reading.page.end]).toEqual([1, 85])
    expect(reading.page.entries.at(-1)?.id).toBe('done')
    const moved = requireHistoryPage(await reader.page({ ...manual, throughEntryId: 'other-branch' }, () => {}))
    expect([moved.page.start, moved.page.end]).toEqual([1, 81])

    // A single large message can also displace the visible row before the count limit.
    branch = [rows[0], entry('large', 'question', 'assistant', 'x'.repeat(NATIVE_HISTORY_RESPONSE_BYTES + 1))] as unknown as NativeHistorySourceSnapshot['branch']
    const large = requireHistoryPage(await reader.page(refresh, () => {}))
    expect([large.page.start, large.page.end]).toEqual([0, 2])
  })

  it('uses SDK-assigned v1 IDs without native path, parser or all-tree admission', async () => {
    const source = vi.fn(async () => snapshot())
    const reader = new NativeHistoryReader('/unused-sdk-root', source)
    readers.push(reader)
    const opens = vi.mocked(fs.open).mock.calls.length
    const stats = vi.mocked(fs.lstat).mock.calls.length
    const response = requireHistoryPage(await reader.page({ target, before: null, limit: 20, sourceRevision: null }, () => {}))
    expect(source).toHaveBeenCalledWith(target.sessionPath, expect.any(Function))
    expect(response.page.entries.map(row => row.id)).toEqual(['sdk-assigned-v1-user'])
    expect(response.sourceRevision).toBe('cached-manager-signature')
    expect(JSON.stringify(response)).not.toContain('private')
    expect(vi.mocked(fs.open).mock.calls.length).toBe(opens)
    expect(vi.mocked(fs.lstat).mock.calls.length).toBe(stats)
    expect(memory).not.toHaveBeenCalled()
  })

  it('shares the original backend for concurrent history and task reads without a native admission gate', async () => {
    let release!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    const source = vi.fn(async () => { await gate; return snapshot() })
    const reader = new NativeHistoryReader('unused-by-injected-backend', source)
    readers.push(reader)
    const opens = vi.mocked(fs.open).mock.calls.length
    const page = reader.page({ target, before: null, limit: 80, sourceRevision: null }, () => {})
    const tasks = reader.taskDisplay(target, () => {})
    release()
    const [result, display] = await Promise.all([page, tasks])
    const history = requireHistoryPage(result)
    expect(history.page.entries.map(item => item.id)).toEqual(['sdk-assigned-v1-user'])
    expect(display.sourceRevision).toBe(history.sourceRevision)
    expect(source).toHaveBeenCalledTimes(2)
    expect(vi.mocked(fs.open).mock.calls.length).toBe(opens)
  })

  it('rejects a different actual SDK session identity before projection', async () => {
    const reader = new NativeHistoryReader('/unused-sdk-root', async () => ({ ...snapshot(), sessionId: 'other-session' }))
    readers.push(reader)
    await expect(reader.index({ target, sourceRevision: null }, () => {})).rejects.toThrow('Native history unavailable')
  })
})

describe.skipIf(!['linux', 'darwin', 'win32'].includes(process.platform))('NativeHistoryReader', () => {
  // On Linux exercise both non-procfs strategies with real fixture files. The
  // same suite below uses native paths, flags and junctions on the target OS.
  it.skipIf(process.platform !== 'linux').each(['darwin', 'win32'])('reads a named %s source without procfs, writes or linked buckets', async platform => {
    const f = await fixture()
    const before = await fs.readFile(f.path)
    vi.stubGlobal('process', Object.create(process, { platform: { value: platform } }))
    try {
      vi.mocked(fs.open).mockImplementation(async (path, flags, mode) => {
        // Linux lacks Darwin O_NOFOLLOW_ANY. Check the real requested flag and
        // translate only at the fixture's syscall boundary.
        if (platform === 'darwin') flags = ((flags as number) & ~0x20000000) | constants.O_NOFOLLOW
        return actualFs.open(path, flags, mode)
      })
      const page = requireHistoryPage(await f.reader.page(f.params, () => {}))
      expect(page.page.leafId).toBe('u1')
      const index = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: page.sourceRevision }, () => {}))
      expect(index.index.landmarks[0]!.entryId).toBe('u1')
      expect(memory).toHaveBeenCalledTimes(1)
      expect(await fs.readFile(f.path)).toEqual(before)
      const calls = vi.mocked(fs.open).mock.calls
      if (platform === 'win32') expect(calls).toEqual([[f.path, constants.O_RDONLY], [f.path, constants.O_RDONLY]])
      else for (const [path, flags] of calls) {
        expect(String(path)).not.toContain('/proc/')
        expect((flags as number) & 0x20000000).toBe(0x20000000)
      }
      await fs.rename(f.bucket, `${f.bucket}-target`)
      await fs.symlink(`${f.bucket}-target`, f.bucket, 'dir')
      await expect(f.reader.page(f.params, () => {})).rejects.toThrow('Native history unavailable')
      expect(memory).toHaveBeenCalledTimes(1)
    } finally { vi.unstubAllGlobals() }
  })

  it.skipIf(process.platform === 'darwin')('rechecks Windows parents before consuming bytes from an already open file', async () => {
    const f = await fixture()
    const moved = `${f.bucket}-moved`
    if (process.platform === 'linux') vi.stubGlobal('process', Object.create(process, { platform: { value: 'win32' } }))
    try {
      let read = false
      let opened: FileHandle | undefined
      vi.mocked(fs.open).mockImplementation(async (...args) => {
        // Keep the exact same file identity behind a redirected bucket.
        await fs.rename(f.bucket, moved)
        await fs.symlink(moved, f.bucket, directoryLink)
        opened = await actualFs.open(...args)
        vi.spyOn(opened, 'read').mockImplementation(async () => { read = true; throw new Error('unexpected read') })
        return opened
      })
      await expect(f.reader.page(f.params, () => {})).rejects.toThrow('Native history unavailable')
      expect(opened?.fd).toBe(-1)
      expect(read).toBe(false)
      expect(memory).not.toHaveBeenCalled()
    } finally { vi.unstubAllGlobals() }
  })

  it('pages a giant jump index by actual G1 budget without clipping IDs or total membership', async () => {
    const count = 6000
    const lines = Array.from({ length: count }, (_, index) => entry(`user-${index}`,
      index === 0 ? null : `user-${index - 1}`, 'user', '😀'.repeat(80)))
    const f = await fixture([header, ...lines])
    let cursor = 0
    let revision: string | null = null
    const ids: string[] = []
    do {
      const response = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: revision, cursor, limit: 4096 }, () => {}))
      expect(response.indexPage.start).toBe(cursor)
      expect(response.indexPage.total).toBe(count)
      expect(response.indexPage.end).toBeGreaterThan(cursor)
      expect(response.indexPage.end - cursor).toBeLessThan(4096)
      expect(Buffer.byteLength(JSON.stringify(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: response })))).toBeLessThan(NATIVE_HISTORY_RESPONSE_BYTES)
      for (const mark of response.index.landmarks) {
        expect(mark.entryIndex).toBe(ids.length)
        expect(mark.ordinal).toBe(ids.length + 1)
        expect(mark.snippet).toBe('😀'.repeat(80))
        ids.push(mark.entryId)
      }
      revision ??= response.sourceRevision
      expect(response.sourceRevision).toBe(revision)
      cursor = response.indexPage.end
    } while (cursor < count)
    expect(ids).toEqual(lines.map(line => line.id))
    expect(memory).toHaveBeenCalledTimes(1)
    await fs.appendFile(f.path, `\n${JSON.stringify(entry('appended', `user-${count - 1}`))}`)
    expect(await f.reader.index({ target: f.target, sourceRevision: revision, cursor: 1 }, () => {}))
      .toEqual({ target: f.target, sourceInvalidated: true })
  })
  it('reads v2 through the actual SDK without writes and keeps persisted IDs across explicit SDK open', async () => {
    const sdk = await vi.importActual<typeof import('@earendil-works/pi-coding-agent')>('@earendil-works/pi-coding-agent')
    memory.mockImplementationOnce((cwd, _options, entries) => sdk.SessionManager.inMemory(cwd, undefined,
      entries as import('@earendil-works/pi-coding-agent').FileEntry[]))
    const f = await fixture([{ ...header, version: 2 }, entry('u1', null), entry('abandoned', 'u1'),
      entry('legacy-hook', 'u1', 'hookMessage', 'private hook'), entry('a1', 'legacy-hook', 'assistant', 'answer')])
    const before = await fs.readFile(f.path)
    const response = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(response.page.leafId).toBe('a1')
    expect(response.page.entries.map(row => [row.id, row.parentId])).toEqual([
      ['u1', null], ['legacy-hook', 'u1'], ['a1', 'legacy-hook']
    ])
    expect(response.page.entries[1]!.message).toBeUndefined()
    expect(memory.mock.calls[0]![2][0].version).toBe(3)
    expect(memory.mock.calls[0]![2][3].message.role).toBe('custom')
    expect(await fs.readFile(f.path)).toEqual(before)
    const index = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: response.sourceRevision }, () => {}))
    expect(index.index.leafId).toBe('a1')
    expect(index.index.landmarks.map(mark => mark.entryId)).toEqual(['u1'])
    expect(memory).toHaveBeenCalledTimes(1)
    expect(await fs.readFile(f.path)).toEqual(before)

    // Explicit session preparation already uses this SDK-owned open path. Its
    // on-disk v2 migration must retain the IDs used by history and expectedLeafId.
    const opened = sdk.SessionManager.open(f.path)
    expect(opened.getLeafId()).toBe(response.page.leafId)
    expect(opened.getBranch().map(row => [row.id, row.parentId])).toEqual(
      response.page.entries.map(row => [row.id, row.parentId]))
    const persisted = sdk.parseSessionEntries(await fs.readFile(f.path, 'utf8'))
    expect(persisted[0]).toMatchObject({ version: 3 })
    expect(persisted.slice(1).map(row => (row as { id: string }).id)).toEqual(['u1', 'abandoned', 'legacy-hook', 'a1'])
    expect(await f.reader.page({ ...f.params, sourceRevision: response.sourceRevision }, () => {}))
      .toEqual({ target: f.target, sourceInvalidated: true })
    const refreshed = requireHistoryPage(await f.reader.page({ ...f.params, anchorEntryId: 'u1' }, () => {}))
    expect(refreshed.page.leafId).toBe('a1')
    expect(refreshed.page.entries[0]!.id).toBe('u1')
  })

  it('reuses branch-wide timing and tool indexes across pages until the source changes', async () => {
    const timings = vi.spyOn(turnProjection, 'scanHistoryBranch')
    const tools = vi.spyOn(toolProjection, 'scanHistoryTools')
    try {
      const f = await fixture([header, entry('u1', null), entry('u2', 'u1')])
      const latest = requireHistoryPage(await f.reader.page({ ...f.params, limit: 1 }, () => {}))
      const older = requireHistoryPage(await f.reader.page({ ...f.params, before: 1, limit: 1, sourceRevision: latest.sourceRevision }, () => {}))
      expect(older.page.entries.map(value => value.id)).toEqual(['u1'])
      expect(timings).toHaveBeenCalledTimes(1)
      expect(tools).toHaveBeenCalledTimes(1)
      await fs.appendFile(f.path, `\n${JSON.stringify(entry('u3', 'u2'))}`)
      const updated = requireHistoryPage(await f.reader.page({ ...f.params, limit: 1 }, () => {}))
      expect(updated.page.entries.map(value => value.id)).toEqual(['u3'])
      expect(timings).toHaveBeenCalledTimes(2)
      expect(tools).toHaveBeenCalledTimes(2)
    } finally {
      timings.mockRestore()
      tools.mockRestore()
    }
  })
  it('constructs with metadata only; preserves bytes, IDs, floating-point JSON and real branch offsets', async () => {
    const f = await fixture([header, entry('u1', null), entry('discarded', 'u1'),
      { type: 'custom', id: 'hidden', parentId: 'u1', timestamp: header.timestamp, data: { private: 'widget' } },
      entry('a1', 'hidden', 'assistant', [{ type: 'text', text: 'answer', textSignature: 'private' },
        { type: 'toolCall', name: 'write', arguments: { secret: true } }])])
    expect(fs.open).not.toHaveBeenCalled()
    expect(memory).not.toHaveBeenCalled()
    const before = await fs.readFile(f.path)
    const response = requireHistoryPage(await f.reader.page({ ...f.params, limit: 2 }, () => {}))
    expect(response.page).toMatchObject({ start: 1, end: 3, total: 3, leafId: 'a1', toolResults: [] })
    expect(response.page.entries.map(value => value.id)).toEqual(['hidden', 'a1'])
    expect(response.page.entries[0]).toEqual({ type: 'custom', id: 'hidden', parentId: 'u1', timestamp: header.timestamp })
    expect(response.page.entries).toHaveLength(response.page.end - response.page.start)
    expect(response.page.entries[1]!.message).toEqual({ role: 'assistant', content: [{ type: 'text', text: 'answer' }], timestamp: 1767225601000.5,
      usage: { cost: { total: 0.0123 } } })
    expect(JSON.stringify(response)).not.toMatch(/widget|private|source"|toolCall|discarded/)
    expect(await fs.readFile(f.path)).toEqual(before)
    expect(before.at(-1)).not.toBe(10)
    expect(memory.mock.calls[0]![2][1].message.usage.cost.total).toBe(0.0123)
    const older = requireHistoryPage(await f.reader.page({ ...f.params, before: 1, limit: 1, sourceRevision: response.sourceRevision }, () => {}))
    expect(older.page.entries[0]!.id).toBe('u1')
    const indexed = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: response.sourceRevision }, () => {}))
    expect(indexed.index.landmarks).toEqual([{ entryId: 'u1', entryIndex: 0, ordinal: 1, snippet: 'u1', timestamp: header.timestamp.replace('00.000', '01.000'), messageTimestamp: 1767225601000.5 }])
    await fs.appendFile(f.path, '\n')
    await expect(f.reader.index({ target: f.target, sourceRevision: response.sourceRevision }, () => {}))
      .resolves.toEqual({ target: f.target, sourceInvalidated: true })
  })

  it('reuses one private snapshot across pages/index while reopening and rechecking the actual source', async () => {
    const f = await fixture([header, entry('u1', null), entry('u2', 'u1')])
    const reads = vi.fn()
    const stats = vi.fn()
    const closes = vi.fn()
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (!isHistoryFile(args[0])) return handle
      return new Proxy(handle, { get(target, property) {
        const value: unknown = Reflect.get(target, property, target)
        if (typeof value !== 'function') return value
        return (...values: unknown[]) => {
          if (property === 'read') reads()
          if (property === 'stat') stats()
          if (property === 'close') closes()
          return Reflect.apply(value, target, values)
        }
      } })
    })
    const first = requireHistoryPage(await f.reader.page({ ...f.params, limit: 1 }, () => {}))
    const readCount = reads.mock.calls.length
    const openCount = vi.mocked(fs.open).mock.calls.length
    const statCount = stats.mock.calls.length
    expect(readCount).toBeGreaterThan(0)
    first.page.entries[0]!.message!.content = 'mutated response'
    const index = requireHistoryIndex(await f.reader.index({ target: { ...f.target, selectionRevision: 2 }, sourceRevision: first.sourceRevision }, () => {}))
    const page = requireHistoryPage(await f.reader.page({ ...f.params, before: 1, limit: 1, sourceRevision: first.sourceRevision }, () => {}))
    expect(index.index.landmarks.map(value => value.snippet)).toEqual(['u1', 'u2'])
    expect(page.page.entries[0]!.id).toBe('u1')
    expect(page.sourceRevision).toBe(first.sourceRevision)
    expect(reads).toHaveBeenCalledTimes(readCount)
    expect(memory).toHaveBeenCalledTimes(1)
    expect(fs.open).toHaveBeenCalledTimes(openCount * 3)
    expect(stats).toHaveBeenCalledTimes(statCount * 3)
    expect(closes).toHaveBeenCalledTimes(3)
    await expect(f.reader.index({ target: f.target, sourceRevision: `nh1:${'0'.repeat(64)}` }, () => {}))
      .resolves.toEqual({ target: f.target, sourceInvalidated: true })
    expect(reads).toHaveBeenCalledTimes(readCount)
  })

  it('returns typed invalidation for verified appends and branch replacements while retaining the new cache', async () => {
    const f = await fixture([header, entry('u1', null), entry('old', 'u1')])
    const first = requireHistoryPage(await f.reader.page(f.params, () => {}))
    await fs.appendFile(f.path, `\n${JSON.stringify(entry('new', 'u1'))}`)
    await expect(f.reader.index({ target: f.target, sourceRevision: first.sourceRevision }, () => {}))
      .resolves.toEqual({ target: f.target, sourceInvalidated: true })
    const appended = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(appended.page.entries.map(value => value.id)).toEqual(['u1', 'new'])
    expect(memory).toHaveBeenCalledTimes(2)
    const replacement = join(f.bucket, 'replacement.jsonl')
    await fs.writeFile(replacement, [header, entry('other', null)].map(value => JSON.stringify(value)).join('\n'))
    await fs.rename(replacement, f.path)
    await expect(f.reader.page({ ...f.params, sourceRevision: appended.sourceRevision }, () => {}))
      .resolves.toEqual({ target: f.target, sourceInvalidated: true })
    const replaced = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: null }, () => {}))
    expect(replaced.index.landmarks.map(value => value.entryId)).toEqual(['other'])
    expect(memory).toHaveBeenCalledTimes(3)
  })

  it('locates exact fresh-branch anchors with live probes and preserves missing-anchor displays through typed invalidation', async () => {
    const f = await fixture([header, entry('u1', null), entry('abandoned', 'u1'),
      entry('u2', 'u1'), entry('u3', 'u2'), entry('u4', 'u3')])
    const anchored = requireHistoryPage(await f.reader.page({ ...f.params, anchorEntryId: 'u2', limit: 2,
      liveProbes: ['sdk:u2'] }, () => {}))
    expect(anchored.page).toMatchObject({ start: 1, end: 3, total: 4, leafId: 'u4' })
    expect(anchored.page.entries.map(row => row.id)).toEqual(['u2', 'u3'])
    expect(anchored.liveMatches).toEqual([{ entryId: 'u2', position: 1 }])
    const tail = requireHistoryPage(await f.reader.page({ ...f.params, anchorEntryId: 'u4', limit: 2 }, () => {}))
    expect(tail.page.entries.map(row => row.id)).toEqual(['u3', 'u4'])
    for (const anchorEntryId of ['missing', 'abandoned']) {
      await expect(f.reader.page({ ...f.params, anchorEntryId, limit: 2 }, () => {}))
        .resolves.toEqual({ target: f.target, sourceInvalidated: true })
    }
    expect(memory).toHaveBeenCalledTimes(1)
  })

  it('returns real malformed and I/O failures rather than stale receipts even with an outdated revision', async () => {
    const f = await fixture()
    const first = requireHistoryPage(await f.reader.page(f.params, () => {}))
    const params = { ...f.params, sourceRevision: first.sourceRevision }
    await fs.writeFile(f.path, '{broken')
    await expect(f.reader.page(params, () => {})).rejects.toThrow('Native history unavailable')
    await expect(f.reader.index({ target: f.target, sourceRevision: first.sourceRevision }, () => {}))
      .rejects.toThrow('Native history unavailable')
    await fs.unlink(f.path)
    await expect(f.reader.page(params, () => {})).rejects.toThrow('Native history unavailable')
    await expect(f.reader.index({ target: f.target, sourceRevision: first.sourceRevision }, () => {}))
      .rejects.toThrow('Native history unavailable')
  })

  it('invalidates metadata-only changes, same-size writes, malformed files and mismatched target identities', async () => {
    const f = await fixture()
    const first = requireHistoryPage(await f.reader.page(f.params, () => {}))
    const source = await fs.stat(f.path)
    await fs.utimes(f.path, source.atime, new Date(source.mtimeMs + 2000))
    const touched = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(touched.sourceRevision).toBe(first.sourceRevision)
    expect(memory).toHaveBeenCalledTimes(2)
    await expect(f.reader.index({ target: { ...f.target, sessionId: 'wrong-session' }, sourceRevision: null }, () => {})).rejects.toThrow()
    requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(memory).toHaveBeenCalledTimes(3)
    await fs.writeFile(f.path, [header, entry('u2', null)].map(value => JSON.stringify(value)).join('\n'))
    await expect(f.reader.page({ ...f.params, sourceRevision: first.sourceRevision }, () => {}))
      .resolves.toEqual({ target: f.target, sourceInvalidated: true })
    const changed = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(changed.page.entries[0]!.id).toBe('u2')
    await fs.writeFile(f.path, '{broken')
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    await fs.writeFile(f.path, [header, entry('u1', null)].map(value => JSON.stringify(value)).join('\n'))
    expect(requireHistoryPage(await f.reader.page(f.params, () => {})).page.entries[0]!.id).toBe('u1')
    expect(memory).toHaveBeenCalledTimes(5)
  })

  it('keeps exact session paths separate even when they name the same source inode', async () => {
    const f = await fixture()
    const first = requireHistoryPage(await f.reader.page(f.params, () => {}))
    const alias = join(f.bucket, 'alias.jsonl')
    await fs.link(f.path, alias)
    // Establish the original snapshot after the link's source ctime change.
    requireHistoryPage(await f.reader.page(f.params, () => {}))
    const calls = memory.mock.calls.length
    const target = { ...f.target, sessionPath: alias }
    const indexed = requireHistoryIndex(await f.reader.index({ target, sourceRevision: first.sourceRevision }, () => {}))
    expect(indexed.target.sessionPath).toBe(alias)
    expect(memory).toHaveBeenCalledTimes(calls + 1)
    requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(memory).toHaveBeenCalledTimes(calls + 2)
    await expect(f.reader.index({ target: { ...f.target, cwd: '/other-workspace' }, sourceRevision: null }, () => {})).rejects.toThrow()
  })

  it('retains a failed actual close on a cache hit and blocks subsequent cached publications', async () => {
    const f = await fixture()
    requireHistoryPage(await f.reader.page(f.params, () => {}))
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (!isHistoryFile(args[0])) return handle
      leakedForCleanup.push(handle)
      return new Proxy(handle, { get(target, property) {
        if (property === 'close') return async () => { throw Error('unknown close') }
        const value: unknown = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    await expect(f.reader.index({ target: f.target, sourceRevision: null }, () => {})).rejects.toMatchObject({ closeUnknown: true })
    vi.mocked(fs.open).mockImplementation(actualFs.open)
    const opens = vi.mocked(fs.open).mock.calls.length
    await expect(f.reader.page(f.params, () => {})).rejects.toMatchObject({ closeUnknown: true })
    await expect(f.reader.shutdown()).rejects.toMatchObject({ closeUnknown: true })
    expect(fs.open).toHaveBeenCalledTimes(opens)
    expect(memory).toHaveBeenCalledTimes(1)
  })

  it('keeps cached reads pending through actual close and scopes selection cancellation to that caller', async () => {
    const f = await fixture()
    requireHistoryPage(await f.reader.page(f.params, () => {}))
    const entered = deferred()
    const release = deferred()
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (isHistoryFile(args[0])) {
        const close = handle.close.bind(handle)
        handle.close = async () => { entered.resolve(); await release.promise; return close() }
      }
      return handle
    })
    let current = true
    const pending = f.reader.index({ target: f.target, sourceRevision: null }, () => { if (!current) throw Error('old selection') })
    const rejected = expect(pending).rejects.toThrow()
    await entered.promise
    current = false
    // This request has an independent set of descriptors. The old close is
    // still held, and the old selection cannot publish or retire this page.
    vi.mocked(fs.open).mockImplementation(actualFs.open)
    try {
      expect(requireHistoryPage(await f.reader.page(f.params, () => {})).page.entries[0]!.id).toBe('u1')
    } finally { release.resolve(); await rejected }
    expect(requireHistoryPage(await f.reader.page(f.params, () => {})).page.entries[0]!.id).toBe('u1')
    expect(memory).toHaveBeenCalledTimes(1)
  })

  it('preserves a summary-only assistant slot on a verified page without replay metadata', async () => {
    const row = entry('a1', 'u1', 'assistant', [{ type: 'thinking', thinking: 'ambiguous',
      thinkingSignature: JSON.stringify({ type: 'reasoning', id: 'rs_test', summary: [{ type: 'summary_text', text: 'Display summary' }],
        encrypted_content: 'private ciphertext' }) }])
    const f = await fixture([header, entry('u1', null), { ...row,
      message: { ...row.message, provider: 'openai-codex', api: 'openai-codex-responses' } }])
    const page = requireHistoryPage(await f.reader.page(f.params, () => {}))
    const frame = { kind: 'response', id: 1, ok: true, value: page }
    const wire = nativeDisplayPayload(frame, 'session.history.page', false)
    expect(wire).toMatchObject({ value: { page: { entries: [expect.anything(), { id: 'a1', message: {
      content: [], _pionThinkingSummary: { source: 'openai-codex-responses', text: 'Display summary', partial: false }
    } }] } } })
    expect(JSON.stringify(wire)).not.toMatch(/ambiguous|ciphertext|thinkingSignature/)
    expect(JSON.stringify(nativeDisplayPayload(frame))).not.toContain('_pionThinkingSummary')
  })

  it('publishes only regenerated user thumbnails and ordered placeholders on the selected page response', async () => {
    const png = Buffer.from(await encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.of(1, 2, 3, 255) })).toString('base64')
    const image = { type: 'image', mimeType: 'image/png', data: png }
    const clean = (value: ReturnType<typeof entry>) => {
      const { source: _source, ...message } = value.message
      return { ...value, message }
    }
    const f = await fixture([header, clean(entry('orphan', null, 'user', [image])),
      clean(entry('u1', null, 'user', [{ type: 'text', text: 'caption' }, image,
        { ...image, data: 'file:///private.png' }, { ...image, mimeType: 'image/gif', data: 'R0lGODlh' }])),
      clean(entry('a1', 'u1', 'assistant', [image])),
      clean(entry('u2', 'a1', 'user', [{ ...image, mimeType: 'image/webp' }]))])
    let selected = true
    const page = requireHistoryPage(await f.reader.page(f.params, () => {}, { assertSelected: () => { if (!selected) throw Error('retired') } }))
    const envelope = { kind: 'response', ok: true, id: 1, value: page }
    const projected = () => JSON.parse(JSON.stringify(nativeDisplayPayload(envelope, 'session.history.page'))).value.page
    const wire = projected()
    expect(wire).toMatchObject({ start: 0, end: 3, total: 3, leafId: 'u2' })
    expect(wire.entries.map((row: { id: string }) => row.id)).toEqual(['u1', 'a1', 'u2'])
    expect(wire.entries[0].message._pionUserImages).toEqual({ version: 1, omitted: 0, items: [
      { partIndex: 1, thumbnail: { mimeType: 'image/png', width: 1, height: 1, data: expect.any(String) } },
      { partIndex: 3, thumbnail: null }
    ] })
    expect(wire.entries[2].message).toMatchObject({ role: 'user', content: [], _pionUserImages: { items: [{ partIndex: 0, thumbnail: null }] } })
    expect(JSON.stringify(wire)).not.toContain(png)
    expect(JSON.stringify(wire)).not.toContain('file:///private.png')
    expect(JSON.stringify(nativeDisplayPayload(envelope))).not.toContain('_pionUserImages')
    expect(nativeDisplayPayload({ kind: 'event', value: { role: 'user', _pionUserImages: image } })).toEqual({ kind: 'event', value: { role: 'user' } })
    selected = false
    expect(projected()).toEqual(page.page)
  })

  it('keeps every source image index across unrelated off-branch metadata', async () => {
    const targetImage = { type: 'image', mimeType: 'image/png', data: 'AAAA' }
    const inputs = Array.from({ length: 40 }, () => targetImage)
    const user = { ...entry('user', null), message: { role: 'user', content: inputs } }
    const f = await fixture([header, user])
    const request = async () => {
      const value = requireHistoryPage(await f.reader.page(f.params, () => {}, { assertSelected: () => {} }))
      return JSON.parse(JSON.stringify(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value }, 'session.history.page'))).value.page
    }
    expect(await request()).toMatchObject({ end: 1, entries: [{ message: { _pionUserImages: {
      version: 1, omitted: 0, items: Array.from({ length: 40 }, (_, partIndex) => ({ partIndex, thumbnail: null }))
    } } }] })
    const metadata = { type: 'custom', customType: 'local-metadata', id: 'metadata', parentId: null, timestamp: header.timestamp }
    await fs.writeFile(f.path, [header, metadata, user].map(row => JSON.stringify(row)).join('\n'))
    const ret = await request()
    expect(ret).toMatchObject({ start: 0, end: 1, total: 1, leafId: 'user' })
    expect(ret.entries[0].message._pionUserImages).toEqual({ version: 1, omitted: 0,
      items: Array.from({ length: 40 }, (_, partIndex) => ({ partIndex, thumbnail: null })) })
  })

  it('returns scoped persisted live evidence across physical windows and rejects conflicting claims', async () => {
    const f = await fixture()
    const receipt = (id: string, parentId: string, entryId: string, inputId: string, cwd = f.target.cwd) => ({
      type: 'custom', customType: 'pion-message-identity', id, parentId, timestamp: header.timestamp,
      data: { version: 1, runtimeId: 'runtime', inputId, entryId, role: 'user', cwd,
        sessionId: f.target.sessionId, sessionPath: f.target.sessionPath }
    })
    const lines = [header, entry('u1', null), entry('discarded', 'u1'), entry('u2', 'u1'),
      receipt('r1', 'u2', 'u1', 'runtime:message:1'), receipt('wrong', 'r1', 'u1', 'runtime:message:9', '/other'),
      receipt('r2', 'wrong', 'u2', 'runtime:message:2'), receipt('r3', 'r2', 'u2', 'runtime:message:3')]
    await fs.writeFile(f.path, lines.map(line => JSON.stringify(line)).join('\n'))
    const latest = requireHistoryPage(await f.reader.page({ ...f.params, limit: 1, liveProbes: [
      'input:runtime:message:1', 'input:runtime:message:2', 'sdk:discarded', 'sdk:unknown'
    ] }, () => {}))
    expect(latest.page.entries.map(slot => slot.id)).toEqual(['r3'])
    expect(latest.liveMatches).toEqual(expect.arrayContaining([
      { entryId: 'discarded', position: null }, { entryId: 'u1', position: 0, inputId: 'runtime:message:1' }
    ]))
    expect(latest.liveMatches).toHaveLength(2)
    const older = requireHistoryPage(await f.reader.page({ ...f.params, before: 2, liveProbes: [], sourceRevision: latest.sourceRevision }, () => {}))
    expect(older.liveMatches).toEqual([{ entryId: 'u1', position: 0, inputId: 'runtime:message:1' }])
  })

  it('preserves actual call/result IDs and omits summaries for mixed media', async () => {
    const result = entry('result-sdk', 'assistant-sdk', 'toolResult', [
      { type: 'text', text: 'original failure' }, { type: 'image', data: 'private-bytes', mimeType: 'image/png' }])
    Object.assign(result.message, { toolCallId: 'call-sdk', toolName: 'read', isError: true })
    const f = await fixture([header, entry('assistant-sdk', null, 'assistant', [
      { type: 'toolCall', id: 'call-sdk', name: 'read', arguments: { path: 'raw-param' } }]), result])
    const page = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(page.page.entries[0]).toMatchObject({ id: 'assistant-sdk', message: { role: 'assistant',
      content: [{ type: 'toolCall', id: 'call-sdk', name: 'read' }] } })
    expect(page.page.entries[1]).toMatchObject({ id: 'result-sdk', message: { role: 'toolResult',
      toolCallId: 'call-sdk', isError: true, content: [] } })
    const wire = nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: page })
    expect(JSON.stringify(wire)).not.toMatch(/arguments|original failure|raw-param|private-bytes|usage|source"|_pionToolSummary/)
  })

  it('suppresses unresolved disk result bodies before budgeting, using duplicates outside the page', async () => {
    const call = (id: string, name: string) => ({ type: 'toolCall', id, name, arguments: { path: 'raw-argument' } })
    const result = (id: string, parentId: string, toolName: unknown, text = 'raw-result', toolCallId = id) => {
      const row = entry(id, parentId, 'toolResult', text)
      Object.assign(row.message, { toolCallId, toolName, isError: false, details: { diff: 'raw-details' } })
      return row
    }
    const f = await fixture([header, entry('u1', null),
      entry('abandoned', 'u1', 'assistant', [call('safe', 'write'), call('orphan', 'write')]),
      entry('a1', 'u1', 'assistant', [call('missing', 'write'), call('conflict', 'edit'), call('invalid', 'write'),
        call('duplicate', 'read'), call('repeated', 'read'), call('safe', 'read')]),
      result('missing', 'a1', undefined),
      result('conflict', 'missing', 'read', 'raw-result' + 'x'.repeat(NATIVE_HISTORY_RESPONSE_BYTES)),
      result('invalid', 'conflict', null), result('duplicate', 'invalid', 'read'),
      result('repeated', 'duplicate', 'read'), result('orphan', 'repeated', 'read'),
      result('safe', 'orphan', 'read', 'retained read output'),
      result('repeat-outside', 'safe', 'read', 'raw-result', 'repeated'),
      entry('late-call', 'repeat-outside', 'assistant', [call('duplicate', 'write')])])
    const value = requireHistoryPage(await f.reader.page({ ...f.params, before: 9, limit: 7 }, () => {}))
    const ids = ['missing', 'conflict', 'invalid', 'duplicate', 'repeated', 'orphan', 'safe']
    const wire = nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value }, 'session.history.page') as { value: typeof value }
    for (const page of [value.page, wire.value.page]) {
      expect(page.entries.map(row => row.id)).toEqual(ids)
      expect(page.entries.map(row => row.message)).toEqual(ids.map(toolCallId => ({
        role: 'toolResult', toolCallId, isError: false, timestamp: 1767225601000.5,
        // The fixture's private source marker also excludes the linked result summary.
        content: []
      })))
      expect(JSON.stringify(page)).not.toMatch(/retained read output|raw-result|raw-details|raw-argument|_pionFileChange/)
    }
  })

  it('charges complete file changes to their actual result rows across page boundaries', async () => {
    const diff = '-1 old\n+1 new\n+2 ' + '样 '.repeat(40_000) + '\n+3 last'
    const assistant = entry('assistant-sdk', 'u1', 'assistant', [
      { type: 'toolCall', id: 'edit-call', name: 'edit', arguments: { path: 'src/example.ts', edits: [{ oldText: 'unused', newText: 'unused' }] } },
      { type: 'toolCall', id: 'write-call', name: 'write', arguments: { path: 'README', content: '中文\n' } }])
    const edit = entry('edit-result', 'assistant-sdk', 'toolResult', [{ type: 'text', text: 'private edit summary' }])
    Object.assign(edit.message, { toolCallId: 'edit-call', toolName: 'edit', isError: false,
      details: { diff, patch: 'private patch' } })
    const write = entry('write-result', 'edit-result', 'toolResult', [{ type: 'text', text: 'private write summary' }])
    Object.assign(write.message, { toolCallId: 'write-call', toolName: 'write', isError: false, [NATIVE_FILE_CHANGE]: { fake: true } })
    const f = await fixture([header, entry('u1', null), assistant, edit, write])
    const value = requireHistoryPage(await f.reader.page({ ...f.params, limit: 2 }, () => {}))
    const wire = nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value }, 'session.history.page') as { value: typeof value }
    expect(wire.value.page.entries.map(row => row.message?.[NATIVE_FILE_CHANGE])).toEqual([
      { version: 1, userEntryId: 'u1', path: 'src/example.ts', kind: 'edit', additions: 3, deletions: 1, diff, omittedLines: 0 },
      { version: 1, userEntryId: 'u1', path: 'README', kind: 'write', additions: 2, deletions: 0, diff: '+1 中文\n+2 ', omittedLines: 0 }
    ])
    // File-change receipts remain independent of the fixture's private output marker.
    expect(wire.value.page.entries.map(row => row.message?._pionToolSummary)).toEqual([undefined, undefined])
    expect(JSON.stringify(wire)).not.toMatch(/private|fake|arguments|details|unused/)
    expect(JSON.stringify(value)).not.toMatch(/private|fake|arguments|details|unused|_pionFileChange/)
    expect(JSON.stringify(nativeDisplayPayload({ kind: 'event', value }))).not.toContain(NATIVE_FILE_CHANGE)
  })

  it('omits unsafe, unlinked, ambiguous, failed, and off-branch file-change records', async () => {
    const cases = [
      { id: 'secret', path: 'src/example.ts', content: 'fine\n' + 'a '.repeat(3000) + '\nAPI_KEY=private-value' },
      { id: 'dotenv', path: '.env.local', content: 'private-value' },
      { id: 'svg', path: 'media/image.SVG', content: '<title>private-value</title>' },
      { id: 'binary', result: { details: { binary: true } } },
      { id: 'nested', result: { parentToolCallId: 'outer' } },
      { id: 'failed', result: { isError: true } },
      { id: 'unknown', result: { isError: undefined } },
      { id: 'wrong', result: { toolName: 'edit' } },
      { id: 'external', path: '/outside/file.txt' },
      { id: 'duplicate' }
    ]
    const call = ({ id, path = 'src/example.ts', content = 'private-value' }: typeof cases[number]) =>
      ({ type: 'toolCall', name: 'write', id, arguments: { path, content } })
    const result = (id: string, parentId: string, toolCallId: string, extra?: object) => {
      const row = entry(id, parentId, 'toolResult', [{ type: 'text', text: 'private-value' }])
      Object.assign(row.message, { toolCallId, toolName: 'write', isError: false, ...extra })
      return row
    }
    const rows = cases.map(({ id, result: extra }, index) => result(`r-${id}`, index ? `r-${cases[index - 1]!.id}` : 'a1', id, extra))
    const f = await fixture([header, entry('u1', null),
      entry('discarded', 'u1', 'assistant', [call({ id: 'off-branch' })]),
      entry('a1', 'u1', 'assistant', [...cases.map(call), call({ id: 'duplicate' }), call({ id: 'another-turn' })]),
      ...rows, result('orphan', rows.at(-1)!.id, 'off-branch'), entry('u2', 'orphan'), result('late', 'u2', 'another-turn')])
    const value = requireHistoryPage(await f.reader.page(f.params, () => {}))
    const wire = JSON.stringify(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value }))
    expect(wire).not.toMatch(/_pionFileChange|private-value|arguments|details|discarded/)
  })

  it('projects full selected-branch tasks independently of history windows without replay', async () => {
    const snapshot = (id: string, parentId: string | null, tasks: unknown[]) => ({
      type: 'custom', customType: 'pion-task-state', id, parentId, timestamp: header.timestamp,
      data: { native: 'pion', tasks }
    })
    const f = await fixture([header,
      snapshot('task', null, [{ id: 1, subject: 'selected', status: 'pending' }]),
      snapshot('abandoned', 'task', [{ id: 2, subject: 'wrong branch', status: 'pending' }]),
      entry('leaf', 'task')])
    const before = await fs.readFile(f.path)
    const display = await f.reader.taskDisplay(f.target, () => {})
    expect(display).toMatchObject({ status: 'persisted-display', target: f.target, leafId: 'leaf',
      tasks: [{ id: 1, title: 'selected', status: 'pending' }] })
    expect(display.sourceRevision).toMatch(/^nh1:[a-f0-9]{64}$/)
    const page = requireHistoryPage(await f.reader.page({ ...f.params, limit: 1 }, () => {}))
    expect(page.sourceRevision).toBe(display.sourceRevision)
    expect(page.page.entries.map(e => e.id)).toEqual(['leaf'])
    expect(await fs.readFile(f.path)).toEqual(before)
    await fs.appendFile(f.path, `\n${JSON.stringify(snapshot('clear', 'leaf', []))}`)
    expect(await f.reader.taskDisplay(f.target, () => {})).toMatchObject({ leafId: 'clear', tasks: [] })
  })
  it('keeps task display pending until actual descriptor closes and rejects old selections', async () => {
    const f = await fixture()
    const entered = deferred(); const released = deferred()
    vi.mocked(fs.open).mockImplementation(async (...args: Parameters<typeof fs.open>) => {
      const handle = await actualFs.open(...args)
      if (isHistoryFile(args[0])) {
        const close = handle.close.bind(handle)
        handle.close = async () => { entered.resolve(); await released.promise; return close() }
      }
      return handle
    })
    let current = true
    const pending = f.reader.taskDisplay(f.target, () => { if (!current) throw new Error('old selection') })
    const outcome = pending.catch(error => error)
    await entered.promise
    let shutdownDone = false
    current = false
    const shutdown = f.reader.shutdown().then(() => { shutdownDone = true })
    await Promise.resolve()
    expect(shutdownDone).toBe(false)
    released.resolve()
    expect(await outcome).toBeInstanceOf(Error)
    await shutdown
    expect(shutdownDone).toBe(true)
  })

  it('retires a caller selection without retiring the connection-owned shared reader', async () => {
    const f = await fixture()
    await expect(f.reader.taskDisplay(f.target, () => { throw new Error('old selection') })).rejects.toBeInstanceOf(Error)
    const current = await f.reader.taskDisplay(f.target, () => {})
    expect(current.status).toBe('persisted-display')
    expect(current.target).toEqual(f.target)
  })

  it('projects only selected-branch validated turn receipts across page boundaries', async () => {
    const startedAt = 1767225601000.5
    const timing = { startedAt, finishedAt: startedAt + 1200, durationMs: 1200, outcome: 'completed' }
    const receipt = (id: string, parentId: string, data: unknown) => ({
      type: 'custom', id, parentId, timestamp: header.timestamp, customType: 'pion-turn-timing', data
    })
    const record = { version: 1, userEntryId: 'u1', inputId: 'runtime:1', ...timing }
    const f = await fixture([header, entry('u1', null),
      receipt('abandoned', 'u1', { ...record, durationMs: -1 }),
      entry('a1', 'u1', 'assistant'), receipt('receipt', 'a1', record)])
    const bytes = await fs.readFile(f.path)
    const response = requireHistoryPage(await f.reader.page({ ...f.params, before: 1, limit: 1 }, () => {}))
    expect(response.page.entries[0]!.message).toMatchObject({ timestamp: startedAt, _pionTurnTiming: timing })
    expect(JSON.stringify(response)).not.toMatch(/runtime:1|pion-turn-timing|abandoned/)
    expect(await fs.readFile(f.path)).toEqual(bytes)
    for (const data of [{ ...record, version: 2 }, { ...record, userEntryId: 'missing' }]) {
      // Unknown claims neither add a timing nor invalidate a real one by reusing its input ID.
      const unknown = await fixture([header, entry('u1', null), entry('u2', 'u1'),
        receipt('r1', 'u2', record), receipt('r2', 'r1', data)])
      const page = requireHistoryPage(await unknown.reader.page({ ...unknown.params, before: 2 }, () => {}))
      expect(page.page.entries[0]!.message?._pionTurnTiming).toEqual(timing)
      expect(page.page.entries[1]!.message).not.toHaveProperty('_pionTurnTiming')
    }
    for (const data of [{ ...record, startedAt: startedAt + 1, durationMs: 1199 }, { ...record, durationMs: -1 }]) {
      const invalid = await fixture([header, entry('u1', null), receipt('receipt', 'u1', data)])
      const page = requireHistoryPage(await invalid.reader.page({ ...invalid.params, before: 1 }, () => {}))
      expect(page.page.entries[0]!.message).toMatchObject({ timestamp: startedAt, _pionTurnTiming: null })
    }
    const conflict = await fixture([header, entry('u1', null), receipt('r1', 'u1', record),
      receipt('r2', 'r1', { ...record, outcome: 'failed' })])
    const page = requireHistoryPage(await conflict.reader.page({ ...conflict.params, before: 1 }, () => {}))
    expect(page.page.entries[0]!.message).toMatchObject({ timestamp: startedAt, _pionTurnTiming: null })
    expect(JSON.stringify(page)).toContain('"_pionTurnTiming":null')

    const reused = await fixture([header, entry('u1', null), receipt('r1', 'u1', record),
      entry('u2', 'r1'), entry('u3', 'u2'), receipt('r2', 'u3', { ...record, userEntryId: 'u2' })])
    const reusedPage = requireHistoryPage(await reused.reader.page({ ...reused.params, before: 4 }, () => {}))
    expect(reusedPage.page.entries[0]!.message?._pionTurnTiming).toBeNull()
    expect(reusedPage.page.entries[2]!.message?._pionTurnTiming).toBeNull()
    expect(reusedPage.page.entries[3]!.message).not.toHaveProperty('_pionTurnTiming')
  })

  it.each([
    ['surrogate-pair boundary', `${'a'.repeat(159)}😀tail`, 'a'.repeat(159)],
    ['NUL display replacement', 'before\0after', 'before\uFFFDafter']
  ])('generates a wire-safe index snippet for %s while preserving source text', async (_name, body, snippet) => {
    const f = await fixture([header, entry('u1', null, 'user', body)])
    const before = await fs.readFile(f.path)
    const indexed = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: null }, () => {}))
    expect(indexed.index.landmarks).toEqual([{
      entryId: 'u1', entryIndex: 0, ordinal: 1, snippet,
      timestamp: '2026-01-01T00:00:01.000Z', messageTimestamp: 1767225601000.5
    }])
    expect(indexed.index.landmarks[0]!.snippet.length).toBeLessThanOrEqual(160)
    const response = requireHistoryPage(await f.reader.page({ ...f.params, sourceRevision: indexed.sourceRevision }, () => {}))
    expect(response.target).toEqual(f.target)
    expect(response.sourceRevision).toBe(indexed.sourceRevision)
    expect(response.page.entries[0]).toMatchObject({
      id: 'u1', parentId: null, message: { content: [{ type: 'text', text: body }] }
    })
    expect(await fs.readFile(f.path)).toEqual(before)
  })

  it('keeps long matching session, entry and parent identities through SDK intake', async () => {
    const sessionId = 's'.repeat(513), user = 'u'.repeat(513)
    const f = await fixture([{ ...header, id: sessionId }, entry(user, null), entry('reply', user, 'assistant')])
    const value = requireHistoryPage(await f.reader.page({ ...f.params, target: { ...f.target, sessionId } }, () => {}))
    expect(value.page.entries.map(row => [row.id, row.parentId])).toEqual([[user, null], ['reply', user]])
  })

  it.each([
    ['partial last line', `${JSON.stringify(header)}\n{"type":`],
    ['v1 without persisted tree IDs', [ { ...header, version: 1 },
      { type: 'message', timestamp: header.timestamp, message: { role: 'user', content: 'legacy' } }
    ].map(value => JSON.stringify(value)).join('\n')],
    ['unversioned v1 without persisted tree IDs', JSON.stringify({ ...header, version: undefined })],
    ['unknown future version', JSON.stringify({ ...header, version: 4 })],
    ['wrong header owner', JSON.stringify({ ...header, cwd: '/other' })],
    ['mismatched long header identity', JSON.stringify({ ...header, id: 's'.repeat(513) })],
    ['NUL header identity', JSON.stringify({ ...header, id: 'session-real\0' })],
    ['NUL entry identity', [header, entry('u\0', null)].map(value => JSON.stringify(value)).join('\n')],
    ['header as parent', [header, entry('u1', header.id)].map(value => JSON.stringify(value)).join('\n')],
    ['missing parent', [header, { ...entry('u1', null), parentId: undefined }].map(value => JSON.stringify(value)).join('\n')],
    ['duplicate entry identity', [header, entry('u1', null), entry('u1', null)].map(value => JSON.stringify(value)).join('\n')],
    ['forward parent/cycle', [header, entry('u1', 'u2'), entry('u2', 'u1')].map(value => JSON.stringify(value)).join('\n')],
    ['orphan parent', [header, entry('u1', 'missing')].map(value => JSON.stringify(value)).join('\n')]
  ])('rejects %s without source repair or SDK intake', async (_name, raw) => {
    const f = await fixture()
    await fs.writeFile(f.path, raw)
    const before = await fs.readFile(f.path)
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    expect(memory).not.toHaveBeenCalled()
    expect(await fs.readFile(f.path)).toEqual(before)
  })

  it('preserves physical slots, explicit empty bodies, real stop reasons and optional SDK clocks', async () => {
    const empty = { ...entry('empty', null, 'assistant', []), message: { role: 'assistant', content: [], stopReason: 'stop' } }
    const tool = entry('tool', 'empty', 'toolResult', [{ type: 'text', text: 'private tool output' }])
    const image = entry('image', 'tool', 'user', [{ type: 'image', data: 'private image', source: 'private source' }])
    const text = { ...entry('text', 'image', 'assistant', [{ type: 'text', text: '' }]),
      message: { role: 'assistant', content: [{ type: 'text', text: '' }], stopReason: 'aborted', timestamp: 0 } }
    const unknown = { ...entry('unknown', 'text', 'assistant', 'unfinished'), message: { role: 'assistant', content: 'unfinished' } }
    const f = await fixture([header, empty, tool, image, text, unknown])
    const response = requireHistoryPage(await f.reader.page({ ...f.params, before: 5 }, () => {}))
    expect(response.page.entries).toHaveLength(5)
    expect(response.page.entries.map(value => value.id)).toEqual(['empty', 'tool', 'image', 'text', 'unknown'])
    expect(response.page.entries[0]!.message).toEqual({ role: 'assistant', content: [], stopReason: 'stop' })
    for (const [index, source] of [[1, tool], [2, image]] as const) {
      expect(response.page.entries[index]).toEqual({ type: source.type, id: source.id, parentId: source.parentId, timestamp: source.timestamp })
    }
    expect(response.page.entries[3]!.message).toEqual({ role: 'assistant', content: [{ type: 'text', text: '' }], stopReason: 'aborted', timestamp: 0 })
    expect(response.page.entries[4]!.message).toEqual({ role: 'assistant', content: [{ type: 'text', text: 'unfinished' }] })
    expect(JSON.stringify(response)).not.toMatch(/private|source"|usage/)
    const indexed = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: response.sourceRevision }, () => {}))
    expect(indexed.index.landmarks[0]).toMatchObject({ entryId: 'image', entryIndex: 2, snippet: '' })
  })

  it.each(['stop', 'length', 'toolUse', 'error', 'aborted', 'pending', 'deferred'])('retains actual assistant stopReason %s', async stopReason => {
    const assistant = entry('a', null, 'assistant', 'answer')
    const f = await fixture([header, { ...assistant, message: { ...assistant.message, stopReason } }])
    const response = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(response.page.entries[0]!.message?.stopReason).toBe(stopReason)
  })

  it.each(['2026-01-01', null, 8640000000000001])('rejects an invalid SDK numeric clock %s', async timestamp => {
    const user = entry('u', null)
    const f = await fixture([header, { ...user, message: { ...user.message, timestamp } }])
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
  })

  it('accepts a 512-character real entry identity and strict parent chain', async () => {
    const id = 'u'.repeat(512)
    const f = await fixture([header, entry(id, null), entry('child', id)])
    const response = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(response.page.entries.map(value => [value.id, value.parentId])).toEqual([[id, null], ['child', id]])
    expect(response.page.leafId).toBe('child')
  })

  it('rejects malformed UTF-8, symlink files, buckets, and direct-path escapes', async () => {
    const f = await fixture()
    await fs.writeFile(f.path, Buffer.from([0xff]))
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    await fs.unlink(f.path)
    const other = join(f.root, 'other.jsonl')
    await fs.writeFile(other, JSON.stringify(header))
    const external = join(f.root, 'external')
    await fs.mkdir(external)
    // Windows file symlinks require developer mode or an elevated token.
    if (process.platform === 'win32') await fs.symlink(external, f.path, 'junction')
    else await fs.symlink(other, f.path)
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    await expect(f.reader.page({ ...f.params, target: { ...f.target, sessionPath: other } }, () => {})).rejects.toThrow()
    await fs.rm(f.path)
    await fs.rmdir(f.bucket)
    await fs.writeFile(join(external, 'history.jsonl'), JSON.stringify(header))
    await fs.symlink(external, f.bucket, directoryLink)
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
  })

  it('pins the first opened root across requests and permanently retires on replacement', async () => {
    const f = await fixture()
    requireHistoryPage(await f.reader.page(f.params, () => {}))
    memory.mockClear()
    const moved = `${f.root}-original`
    roots.push(moved)
    await fs.rename(f.root, moved)
    await fs.mkdir(f.bucket, { recursive: true })
    await fs.writeFile(f.path, [header, entry('replacement', null)].map(value => JSON.stringify(value)).join('\n'))
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    await fs.rm(f.root, { recursive: true })
    await fs.rename(moved, f.root)
    // Restoring the original inode does not revive a retired owner.
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
    expect(memory).not.toHaveBeenCalled()
    await f.reader.shutdown()
  })

  it.each(['replacement', 'unreadable'] as const)('discards a final-pass ancestor %s failure and permits a fresh read after restoration', async kind => {
    const f = await fixture()
    const ancestor = join(f.root, 'ancestor')
    const root = join(ancestor, 'agent')
    const bucket = sessionDiscoveryDirectory(header.cwd, root)
    await fs.mkdir(bucket, { recursive: true })
    const path = join(bucket, 'history.jsonl')
    await fs.writeFile(path, [header, entry('u1', null)].map(line => JSON.stringify(line)).join('\n'))
    const reader = new NativeHistoryReader(root)
    readers.push(reader)
    const params = { ...f.params, target: { ...f.target, sessionPath: path } }
    requireHistoryPage(await reader.page(params, () => {}))
    memory.mockClear()
    await fs.appendFile(path, '\n') // Invalidate the byte cache to enter the read hook below.
    const moved = `${ancestor}-held`
    let finalPass = false
    const opened = new Set<FileHandle>()
    const closed = new Set<FileHandle>()
    vi.mocked(fs.lstat).mockImplementation(async (...args) => {
      if (kind === 'unreadable' && finalPass && String(args[0]) === ancestor) throw new Error('ancestor unavailable')
      return actualFs.lstat(...args)
    })
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      opened.add(handle)
      return new Proxy(handle, { get(target, property) {
        if (property === 'read' && isHistoryFile(args[0])) return async (...readArgs: unknown[]) => {
          const result = await Reflect.apply(target.read, target, readArgs)
          if (!result.bytesRead && !finalPass) {
            finalPass = true
            if (kind === 'replacement') {
              await fs.rename(ancestor, moved)
              await fs.mkdir(ancestor)
            }
          }
          return result
        }
        if (property === 'close') return async () => { await target.close(); closed.add(target) }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    await expect(reader.page(params, () => {})).rejects.toThrow()
    expect(finalPass).toBe(true)
    expect(opened.size).toBeGreaterThan(0)
    expect(closed).toEqual(opened)
    if (kind === 'replacement') {
      await fs.rmdir(ancestor)
      await fs.rename(moved, ancestor)
    }
    vi.mocked(fs.lstat).mockImplementation(actualFs.lstat)
    const restored = requireHistoryPage(await reader.page(params, () => {}))
    expect(restored.page.entries.map(row => row.id)).toEqual(['u1'])
    requireHistoryIndex(await reader.index({ target: params.target, sourceRevision: restored.sourceRevision }, () => {}))
    expect(memory).toHaveBeenCalledTimes(1)
    await reader.shutdown()
  })

  it('reads configured SDK root ancestor aliases without changing logical session paths', async () => {
    const f = await fixture()
    const alias = `${f.root}-alias`
    roots.push(alias)
    await fs.symlink(f.root, alias, directoryLink)
    const root = join(alias, 'nested', 'agent')
    const bucket = sessionDiscoveryDirectory(header.cwd, root)
    await fs.mkdir(bucket, { recursive: true })
    const path = join(bucket, 'history.jsonl')
    await fs.writeFile(path, JSON.stringify(header))
    const reader = new NativeHistoryReader(process.platform === 'win32' ? root.replaceAll('\\', '/') : root)
    readers.push(reader)
    const before = await fs.readFile(path)
    const result = requireHistoryPage(await reader.page({ ...f.params, target: { ...f.target, sessionPath: path } }, () => {}))
    expect(result.target.sessionPath).toBe(path)
    expect(result.page.total).toBe(0)
    expect(memory).toHaveBeenCalledTimes(1)
    expect(await fs.readFile(path)).toEqual(before)
  })

  it('retries a concurrent runtime metadata append without retiring the reader or writing the source', async () => {
    const f = await fixture()
    let appended = false
    const metadata = { type: 'session_info', id: 'info1', parentId: 'u1', timestamp: header.timestamp, name: 'renamed' }
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (!isHistoryFile(args[0])) return handle
      return new Proxy(handle, { get(target, property) {
        if (property === 'read') return async (...readArgs: unknown[]) => {
          const result = await Reflect.apply(target.read, target, readArgs)
          if (!appended) {
            appended = true
            await fs.appendFile(f.path, `\n${JSON.stringify(metadata)}`)
            // An unrelated session changes the bucket stamp as well.
            await fs.writeFile(join(f.bucket, 'other.jsonl'), JSON.stringify(header))
          }
          return result
        }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    const result = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(appended).toBe(true)
    expect(result.page.entries.map(row => row.id)).toEqual(['u1', 'info1'])
    const before = await fs.readFile(f.path)
    const indexed = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: result.sourceRevision }, () => {}))
    expect(indexed.sourceRevision).toBe(result.sourceRevision)
    expect(await fs.readFile(f.path)).toEqual(before)
  })

  it('invalidates a stale revision after metadata append while allowing a fresh read on the same owner', async () => {
    const f = await fixture()
    const first = requireHistoryPage(await f.reader.page(f.params, () => {}))
    await fs.appendFile(f.path, `\n${JSON.stringify({ type: 'custom', customType: 'pion:runtime',
      id: 'metadata', parentId: 'u1', timestamp: header.timestamp, data: {} })}`)
    await expect(f.reader.index({ target: f.target, sourceRevision: first.sourceRevision }, () => {}))
      .resolves.toEqual({ target: f.target, sourceInvalidated: true })
    const refreshed = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(refreshed.sourceRevision).not.toBe(first.sourceRevision)
    expect(refreshed.page.entries.map(row => row.id)).toEqual(['u1', 'metadata'])
    const indexed = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: refreshed.sourceRevision }, () => {}))
    expect(indexed.index.totalEntries).toBe(2)
  })

  it.each(['source bytes', 'line bytes', 'line nodes', 'total nodes', 'depth', 'entries'] as const)(
    'reads beyond the former %s intake cap without writing the source', async kind => {
      const f = await fixture()
      const custom = (id: string, data?: unknown) => ({ type: 'custom', id, parentId: null, timestamp: header.timestamp,
        ...(data === undefined ? {} : { data }) })
      let raw: string
      if (kind === 'source bytes' || kind === 'line bytes') {
        raw = JSON.stringify(custom('c', 'x'.repeat((kind === 'source bytes' ? 64 : 8) * 1024 * 1024 + 1)))
      } else if (kind === 'line nodes') raw = JSON.stringify(custom('c', Array(100_001).fill(null)))
      else if (kind === 'depth') raw = `${JSON.stringify(custom('c')).slice(0, -1)},"data":${'['.repeat(256)}0${']'.repeat(256)}}`
      else if (kind === 'entries') raw = Array.from({ length: 100_001 }, (_, i) => JSON.stringify(custom(`c${i}`))).join('\n')
      else raw = Array.from({ length: 20 }, (_, i) => JSON.stringify(custom(`c${i}`, Array(60_000).fill(null)))).join('\n')
      await fs.writeFile(f.path, `${JSON.stringify(header)}\n${raw}`)
      const before = await fs.stat(f.path, { bigint: true })
      const result = requireHistoryPage(await f.reader.page(f.params, () => {}))
      expect(result.page.entries.at(-1)?.type).toBe('custom')
      expect(memory).toHaveBeenCalledTimes(1)
      const after = await fs.stat(f.path, { bigint: true })
      expect([after.ino, after.size, after.mtimeNs]).toEqual([before.ino, before.size, before.mtimeNs])
    }
  )

  it('uses SDK JSON key semantics for opaque metadata', async () => {
    const f = await fixture()
    await fs.writeFile(f.path, `${JSON.stringify(header)}\n${JSON.stringify(entry('u1', null)).slice(0, -1)},"opaque":{"a":1,"\\u0061":2}}`)
    const result = requireHistoryPage(await f.reader.page(f.params, () => {}))
    expect(result.page.entries.map(row => row.id)).toEqual(['u1'])
    expect(memory.mock.calls[0]![2][1].opaque).toEqual({ a: 2 })
  })

  it.skipIf(process.platform === 'win32')('holds ancestor descriptor closes after owner retirement', async () => {
    const f = await fixture()
    const entered = deferred()
    const release = deferred()
    let current = true
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (String(args[0]) !== '/') return handle
      return new Proxy(handle, { get(target, property) {
        if (property === 'stat') return async (...statArgs: unknown[]) => {
          const result = await Reflect.apply(target.stat, target, statArgs)
          current = false
          return result
        }
        if (property === 'close') return async () => { entered.resolve(); await release.promise; await target.close() }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    const request = expect(f.reader.page(f.params, () => { if (!current) throw new Error('retired owner') })).rejects.toThrow()
    await entered.promise
    let settled = false
    const shutdown = f.reader.shutdown().then(() => { settled = true })
    await Promise.resolve()
    expect(settled).toBe(false)
    release.resolve()
    await request
    await shutdown
    expect(memory).not.toHaveBeenCalled()
  })

  it('rejects a path/FD stamp change and holds actual close work after retirement', async () => {
    const f = await fixture()
    const entered = deferred()
    const release = deferred()
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (!isHistoryFile(args[0])) return handle
      return new Proxy(handle, { get(target, property) {
        if (property === 'read') return async (...readArgs: unknown[]) => {
          const result = await Reflect.apply(target.read, target, readArgs)
          await fs.appendFile(f.path, '\n')
          return result
        }
        if (property === 'close') return async () => { entered.resolve(); await release.promise; await target.close() }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    const request = f.reader.page(f.params, () => {})
    const rejection = expect(request).rejects.toThrow()
    await entered.promise
    let settled = false
    const shutdown = f.reader.shutdown().then(() => { settled = true })
    await Promise.resolve()
    expect(settled).toBe(false)
    release.resolve()
    await rejection
    await shutdown
    await expect(f.reader.page(f.params, () => {})).rejects.toThrow()
  })

  it.each(process.platform === 'win32' ? ['source'] : ['source', 'ancestor'])('quarantines unknown %s close, retaining the descriptor and rejecting clean shutdown', async kind => {
    const f = await fixture()
    vi.mocked(fs.open).mockImplementation(async (...args) => {
      const handle = await actualFs.open(...args)
      if (kind === 'ancestor' ? String(args[0]) !== '/' : !isHistoryFile(args[0])) return handle
      leakedForCleanup.push(handle)
      return new Proxy(handle, { get(target, property) {
        if (property === 'close') return async () => { throw new Error('unknown close') }
        const value = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      } })
    })
    await expect(f.reader.page(f.params, () => {})).rejects.toMatchObject({ closeUnknown: true })
    const openCalls = vi.mocked(fs.open).mock.calls.length
    const statCalls = vi.mocked(fs.lstat).mock.calls.length
    // Even a fresh caller selection and restored close implementation cannot
    // revive this connection's quarantined reader or admit new filesystem I/O.
    vi.mocked(fs.open).mockImplementation(actualFs.open)
    await expect(f.reader.page(f.params, () => {})).rejects.toMatchObject({ closeUnknown: true })
    await expect(f.reader.index({ target: f.target, sourceRevision: null }, () => {})).rejects.toMatchObject({ closeUnknown: true })
    await expect(f.reader.taskDisplay(f.target, () => {})).rejects.toMatchObject({ closeUnknown: true })
    expect(vi.mocked(fs.open).mock.calls.length).toBe(openCalls)
    expect(vi.mocked(fs.lstat).mock.calls.length).toBe(statCalls)
    expect(leakedForCleanup.every(handle => handle.fd >= 0)).toBe(true)
    await expect(f.reader.shutdown()).rejects.toMatchObject({ closeUnknown: true })
    expect(memory).not.toHaveBeenCalled()
  })

  it('preserves complete logical large text and its source snapshot independently of physical G1 frames', async () => {
    const body = 'x'.repeat(8 * 1024 * 1024 + 1)
    const f = await fixture([header, entry('u1', null, 'user', body)])
    const before = await fs.readFile(f.path)
    const value = requireHistoryPage(await f.reader.page(f.params, () => {}))
    const wire = nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value }, 'session.history.page') as { value: typeof value }
    expect(Buffer.byteLength(JSON.stringify(wire))).toBeGreaterThan(NATIVE_HISTORY_RESPONSE_BYTES)
    expect(wire.value.page.entries[0]!.message!.content).toMatchObject([{ type: 'text', text: body }])
    expect(await fs.readFile(f.path)).toEqual(before)
    expect(memory.mock.calls[0]![2][1].message.content).toBe(body)
    const index = requireHistoryIndex(await f.reader.index({ target: f.target, sourceRevision: value.sourceRevision }, () => {}))
    expect(index.index.landmarks[0]!.snippet).toBe('x'.repeat(160))
  })

  it('keeps complete oversized message slots and dense pages around their real cursor', async () => {
    const calls = Array.from({ length: 20_000 }, (_, i) => ({ type: 'toolCall', id: `call-${i}`, name: 'read' }))
    const f = await fixture([header, entry('a1', null, 'assistant', calls), entry('u1', 'a1')])
    const oversized = requireHistoryPage(await f.reader.page({ ...f.params, before: 1, limit: 1 }, () => {}))
    expect(oversized.page).toMatchObject({ start: 0, end: 1, total: 2, entries: [{ id: 'a1', type: 'message' }] })
    expect(oversized.page.entries[0]!.message!.content).toHaveLength(calls.length)
    const next = requireHistoryPage(await f.reader.page({ ...f.params, limit: 1, sourceRevision: oversized.sourceRevision }, () => {}))
    expect(next.page.entries.map(row => row.id)).toEqual(['u1'])
    const dense = await fixture([header, ...Array.from({ length: 4 }, (_, i) => entry(`a${i}`, i ? `a${i - 1}` : null,
      'assistant', calls.slice(0, 1800)))])
    const tail = requireHistoryPage(await dense.reader.page(dense.params, () => {}))
    expect(tail.page).toMatchObject({ start: 0, end: 4, total: 4 })
    expect(tail.page.entries.map(row => row.id)).toEqual(Array.from({ length: 4 - tail.page.start }, (_, i) => `a${tail.page.start + i}`))
    const anchored = requireHistoryPage(await dense.reader.page({ ...dense.params, anchorEntryId: 'a0' }, () => {}))
    expect(anchored.page.start).toBe(0)
    expect(anchored.page.entries[0]!.id).toBe('a0')
  })

  it('fences stale selections before I/O and keeps the connection reader available for a current caller', async () => {
    const f = await fixture()
    requireHistoryPage(await f.reader.page(f.params, () => {}))
    const openCalls = vi.mocked(fs.open).mock.calls.length
    const statCalls = vi.mocked(fs.lstat).mock.calls.length
    memory.mockClear()
    let current = true
    const assertCurrent = () => { if (!current) throw new Error('retired selection') }
    const pending = f.reader.page(f.params, assertCurrent)
    current = false
    await expect(pending).rejects.toThrow()
    await expect(f.reader.page(f.params, assertCurrent)).rejects.toThrow()
    expect(vi.mocked(fs.open).mock.calls.length).toBe(openCalls)
    expect(vi.mocked(fs.lstat).mock.calls.length).toBe(statCalls)
    expect(memory).not.toHaveBeenCalled()
    current = true
    const response = requireHistoryPage(await f.reader.page(f.params, assertCurrent))
    expect(response.page.entries.map(value => value.id)).toEqual(['u1'])
  })
})
