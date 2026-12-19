import { lstat, mkdir, mkdtemp, readFile, rename, rm, utimes, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { CURRENT_SESSION_VERSION, SessionManager } from '@earendil-works/pi-coding-agent'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { sessionDiscoveryDirectory } from '../../../../src/main/agent/session-discovery'
import { UsageLedger } from '../../../../src/main/usage-ledger'
import { openAgentService, type AgentService } from '../../../../src/host/agent-service'
import { AGENT_METHODS, parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { AGENT_READ_ONLY_METHODS } from '../../../../src/host/agent-read-only'
import { encodedHistoryPages, historyPublications } from '../../../../src/host/native/conversation/history-transfer'
import type { NativeHistoryReader, NativeHistorySource, NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import type { NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'
import type { NativeP4SessionMutationReceipt } from '../../../../src/shared/desktop-protocol/native-p4-sessions'

const reader = vi.hoisted(() => ({ construct: vi.fn(), page: vi.fn(), index: vi.fn(), recall: vi.fn(), selectSdkSource: vi.fn(), retire: vi.fn(), shutdown: vi.fn() }))
vi.mock('../../../../src/host/native/conversation/history-reader', () => ({ NativeHistoryReader: class {
  constructor(root: string, source?: unknown) {
    if (source) reader.construct(root, source)
    else reader.construct(root)
  }
  page = reader.page
  index = reader.index
  recall = reader.recall
  selectSdkSource = reader.selectSdkSource
  retire = reader.retire
  shutdown = reader.shutdown
} }))

const roots: string[] = []
const services: AgentService[] = []
const target = { cwd: '/exact/worktree', sessionPath: '/exact/sdk/sessions/session.jsonl', sessionId: 'real-session', selectionRevision: 7 }
const pageParams = { target, before: 4, limit: 2, sourceRevision: 'opaque-source' }
const indexParams = { target, sourceRevision: null }
const pinnedIndex = { target, sourceRevision: 'opaque-source', snapshotId: 'history-12345678-1234-1234-1234-123456789abc' }
const deferred = <T>() => {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(accept => { resolve = accept })
  return { promise, resolve }
}
async function fixture(readOnly = true) {
  const root = await mkdtemp(join(tmpdir(), 'pion-history-service-'))
  roots.push(root)
  const paths = { userData: join(root, 'profile'), sdkAgentDir: join(root, 'fixed-sdk'),
    nodeExecutable: join(root, 'absent-node'), runtimeEntry: join(root, 'absent-runtime'), readOnly }
  const service = await openAgentService(paths, () => {})
  services.push(service)
  return { service, paths }
}
beforeEach(() => {
  for (const mock of Object.values(reader)) mock.mockReset()
  reader.shutdown.mockResolvedValue(undefined)
})
afterEach(async () => {
  for (const service of services.splice(0)) { try { await service.shutdown() } catch { /* asserted quarantine below */ } }
  for (const root of roots.splice(0)) await rm(root, { recursive: true, force: true })
})

it('strictly validates history parameters while preserving ordinary G1 methods', () => {
  const frame = (method: string, params: unknown) => JSON.stringify({ kind: 'request', id: 1, method, params })
  expect(parseAgentRequest(frame('session.history.page', pageParams)).params).toEqual(pageParams)
  expect(parseAgentRequest(frame('session.history.index', indexParams)).params).toEqual(indexParams)
  expect(parseAgentRequest(frame('session.history.index', pinnedIndex)).params).toEqual(pinnedIndex)
  expect(() => parseAgentRequest(frame('session.history.index', { ...pinnedIndex, windowed: true }))).toThrow()
  expect(() => parseAgentRequest(frame('session.history.page', { ...pageParams, windowed: false }))).toThrow()
  expect(() => parseAgentRequest(frame('session.history.index', { ...pinnedIndex, sourceRevision: null }))).toThrow()
  expect(parseAgentRequest(frame('session.history.page', { ...pageParams, limit: 201 })).params).toMatchObject({ limit: 201 })
  expect(() => parseAgentRequest(frame('session.history.index', { ...indexParams, limit: 0 }))).toThrow()
  expect(() => parseAgentRequest(frame('session.history.index', { ...indexParams, target: { ...target, selectionRevision: 0 } }))).toThrow()
  const duplicate = frame('session.history.page', pageParams).replace('"limit":2', '"limit":1,"limit":2')
  expect(() => parseAgentRequest(duplicate)).toThrow()
  expect(parseAgentRequest(frame('session.entries', null)).method).toBe('session.entries')
  expect(parseAgentRequest(frame('agent.start', { cwd: '/ordinary' })).method).toBe('agent.start')
})

it('lazily binds the fixed root and forwards the exact target/page/index without SDK startup', async () => {
  const { service, paths } = await fixture()
  const status = await service.request({ kind: 'request', id: 1, method: 'control.status', params: null })
  expect(status).toMatchObject({ agentEnabled: false, readOnly: true, methods: [...AGENT_READ_ONLY_METHODS] })
  expect(reader.construct).not.toHaveBeenCalled()
  await expect(service.request({ kind: 'request', id: 2, method: 'session.history.page', params: { ...pageParams, limit: 0 } })).rejects.toThrow()
  expect(reader.construct).not.toHaveBeenCalled()
  const sdkRoot = paths.sdkAgentDir
  paths.sdkAgentDir = '/later-untrusted-root'
  const pageResult = { target, sourceRevision: 'receipt', page: { entries: [] } }
  const indexResult = { target, sourceRevision: 'receipt', index: { userEntries: [] } }
  reader.page.mockResolvedValue(pageResult)
  reader.index.mockResolvedValue(indexResult)
  await expect(service.request({ kind: 'request', id: 3, method: 'session.history.page', params: pageParams })).resolves.toBe(pageResult)
  await expect(service.request({ kind: 'request', id: 4, method: 'session.history.index', params: indexParams })).resolves.toBe(indexResult)
  expect(reader.construct).toHaveBeenCalledTimes(1)
  expect(reader.construct).toHaveBeenCalledWith(sdkRoot)
  expect(reader.page).toHaveBeenCalledWith(pageParams, expect.any(Function), undefined)
  expect(reader.index).toHaveBeenCalledWith(indexParams, expect.any(Function))
  await expect(service.request({ kind: 'request', id: 5, method: 'session.history.index', params: pinnedIndex })).resolves.toBe(indexResult)
  expect(reader.index).toHaveBeenLastCalledWith(pinnedIndex, reader.index.mock.calls[0]![1])
  await expect(lstat(paths.nodeExecutable)).rejects.toMatchObject({ code: 'ENOENT' })
})

it('keeps one selected guard across complete chunks and forwards it before SDK open', async () => {
  const snapshot = { sessionId: target.sessionId, entries: [], branch: [], contextEntries: [], leafId: null, sourceRevision: 'private' }
  const source = vi.spyOn(AgentBridge.prototype, 'getSessionHistorySnapshot').mockResolvedValue(snapshot)
  try {
    const { service } = await fixture(false)
    await service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target } })
    reader.page.mockResolvedValue({})
    const params = { target, before: null, limit: 200, sourceRevision: null,
      transfer: { snapshotId: null, offset: 0, baseRevision: null } }
    for (const id of [2, 3]) await service.request({ kind: 'request', id, method: 'session.history.page', params })
    const guard = reader.page.mock.calls[0]![1] as () => void
    expect(reader.page.mock.calls[1]![1]).toBe(guard)
    reader.index.mockResolvedValue({})
    await service.request({ kind: 'request', id: 4, method: 'session.history.index', params: pinnedIndex })
    expect(reader.index).toHaveBeenCalledWith(pinnedIndex, guard)
    expect(() => guard()).not.toThrow()
    const readSource = reader.construct.mock.calls[0]![1] as (path: string, check: () => void) => Promise<unknown>
    await expect(readSource(target.sessionPath, guard)).resolves.toBe(snapshot)
    expect(source).toHaveBeenCalledWith(target.sessionPath, guard)
    await service.request({ kind: 'request', id: 5, method: 'conversation.select',
      params: { target: { ...target, selectionRevision: target.selectionRevision + 1 } } })
    expect(() => guard()).toThrow()
    await expect(service.request({ kind: 'request', id: 6, method: 'session.history.page', params })).rejects.toThrow()
    await expect(service.request({ kind: 'request', id: 7, method: 'session.history.index', params: pinnedIndex })).rejects.toThrow()
    expect(reader.page).toHaveBeenCalledTimes(2)
    expect(reader.index).toHaveBeenCalledTimes(1)
    await service.request({ kind: 'request', id: 8, method: 'session.history.index', params: indexParams })
    expect(reader.index).toHaveBeenCalledTimes(2) // legacy owner-scoped text read
    expect(reader.index.mock.calls[1]![1]).not.toBe(guard)
  } finally { source.mockRestore() }
})

async function useActualReader() {
  const { NativeHistoryReader: ActualReader } = await vi.importActual<typeof import('../../../../src/host/native/conversation/history-reader')>(
    '../../../../src/host/native/conversation/history-reader')
  let actual!: NativeHistoryReader
  reader.construct.mockImplementation((root: string, source?: NativeHistorySource) => { actual = new ActualReader(root, source) })
  reader.selectSdkSource.mockImplementation((...args: Parameters<NativeHistoryReader['selectSdkSource']>) => actual.selectSdkSource(...args))
  reader.page.mockImplementation((...args: Parameters<NativeHistoryReader['page']>) => actual.page(...args))
  reader.index.mockImplementation((...args: Parameters<NativeHistoryReader['index']>) => actual.index(...args))
  reader.recall.mockImplementation((...args: Parameters<NativeHistoryReader['recall']>) => actual.recall(...args))
  reader.retire.mockImplementation(() => actual.retire())
  reader.shutdown.mockImplementation(() => actual.shutdown())
  return () => actual
}

it('reads a discovered v2 session through the explicit read-only service without SDK open or migration', async () => {
  await useActualReader()
  const { service, paths } = await fixture()
  const cwd = join(roots.at(-1)!, '项目 A')
  const bucket = sessionDiscoveryDirectory(cwd, paths.sdkAgentDir)
  await mkdir(bucket, { recursive: true })
  const sessionPath = join(bucket, '会话 A.jsonl')
  const timestamp = '2026-01-01T00:00:00.000Z'
  const raw = [
    { type: 'session', version: 2, id: target.sessionId, timestamp, cwd },
    { type: 'message', id: 'u1', parentId: null, timestamp, message: { role: 'user', content: 'fixture' } }
  ].map(row => JSON.stringify(row)).join('\r\n')
  await writeFile(sessionPath, raw)
  const open = vi.spyOn(SessionManager, 'open')
  const rows = await service.request({ kind: 'request', id: 1, method: 'session.list', params: { cwd } })
  expect(rows).toMatchObject([{ projectCwd: cwd, path: sessionPath, id: target.sessionId }])
  const selected = { ...target, cwd, sessionPath }
  const response = await service.request({ kind: 'request', id: 2, method: 'session.history.page', params: {
    target: selected, before: null, limit: null, sourceRevision: null, transfer: { snapshotId: null, offset: 0, baseRevision: null }
  } }) as NativeHistoryPageResponse
  expect(response).toMatchObject({ target: selected, page: { leafId: 'u1', total: 1 }, transfer: { done: true } })
  await expect(service.request({ kind: 'request', id: 3, method: 'session.history.index', params: {
    target: selected, sourceRevision: response.sourceRevision
  } })).resolves.toMatchObject({ index: { sessionPath, landmarks: [{ entryId: 'u1', snippet: 'fixture' }] } })
  expect(open).not.toHaveBeenCalled()
  expect(await readFile(sessionPath, 'utf8')).toBe(raw)
})

it('recalls original images and frozen references by selected SDK entry, issuing fresh draft IDs', async () => {
  const actual = await useActualReader()
  const { service } = await fixture(false)
  const gif = { type: 'image' as const, mimeType: 'image/gif', data: 'R0lGODlh' }
  const text = 'same\n\n[文件参考 @notes.md]\n<reference-content>\nfrozen\n</reference-content>'
    + '\n\n[文件参考 @empty.txt]\n<reference-content>\n\n</reference-content>'
  const branch: NativeHistorySourceSnapshot['branch'] = [
    { type: 'message', id: 'mixed', parentId: null, timestamp: 'now', message: { role: 'user', timestamp: 1,
      content: [{ type: 'text', text }, gif, { ...gif, data: 'YWJj', mimeType: 'image/webp' }] } },
    { type: 'message', id: 'only', parentId: 'mixed', timestamp: 'now', message: { role: 'user', content: [gif], timestamp: 2 } },
    { type: 'message', id: 'plain', parentId: 'only', timestamp: 'now', message: { role: 'user', content: 'same', timestamp: 3 } }
  ]
  const source = vi.spyOn(AgentBridge.prototype, 'getSessionHistorySnapshot').mockResolvedValue({
    sessionId: target.sessionId, entries: branch, branch, contextEntries: [], leafId: 'plain', sourceRevision: 'one'
  })
  let id = 0
  const request = (method: Parameters<AgentService['request']>[0]['method'], params: unknown) =>
    service.request({ kind: 'request', id: ++id, method, params })
  const recall = (entryId: string) => request('attachments.recall', { target, entryId }) as
    Promise<{ attachments: { id: string }[]; references: { id: string }[] }>
  try {
    await expect(recall('mixed')).rejects.toThrow()
    expect(source).not.toHaveBeenCalled()
    await request('conversation.select', { target, viewEpoch: 1 })
    const mixed = await recall('mixed')
    expect(mixed).toMatchObject({ target, entryId: 'mixed', text: 'same',
      attachments: [{ mimeType: 'image/gif', byteLength: 6 }, { mimeType: 'image/webp', byteLength: 3 }],
      references: [{ name: 'notes.md' }, { name: 'empty.txt' }] })
    expect(JSON.stringify(mixed)).not.toMatch(/R0lGODlh|YWJj|frozen|reference-content/)
    const snapshot = await actual().recall(target, 'mixed', () => {})
    expect(snapshot.attachments.map(item => Buffer.from(item.bytes).toString('base64'))).toEqual([gif.data, 'YWJj'])
    await expect(request('references.preview', { target, id: mixed.references[0]!.id })).resolves.toMatchObject({ text: 'frozen' })
    await request('attachments.release', { target, ids: mixed.attachments.map(item => item.id) })
    expect((await recall('mixed')).attachments[0]!.id).not.toBe(mixed.attachments[0]!.id)
    await expect(recall('only')).resolves.toMatchObject({ text: '', attachments: [{ mimeType: 'image/gif' }], references: [] })
    await expect(recall('plain')).resolves.toMatchObject({ text: 'same', attachments: [], references: [] })
    await expect(recall('off-branch')).rejects.toThrow()
  } finally { source.mockRestore() }
})

it('projects only the selected SDK window and full landmarks, including dense cross-page jumps', async () => {
  await useActualReader()
  const { service } = await fixture(false)
  const branch = Array.from({ length: 170 }, (_, i): NativeHistorySourceSnapshot['branch'][number] => ({
    type: 'message', id: `u${i}`, parentId: i ? `u${i - 1}` : null, timestamp: '2026-01-01T00:00:00.000Z',
    message: { role: 'user', content: i < 85 ? 'x'.repeat(24000) : `tail ${i}`, timestamp: i + 1 }
  }))
  const source = vi.spyOn(AgentBridge.prototype, 'getSessionHistorySnapshot').mockResolvedValue({
    sessionId: target.sessionId, entries: branch, branch, contextEntries: branch.slice(-1),
    leafId: 'u169', sourceRevision: 'private-window', immutableEntries: true
  })
  let id = 0
  const request = (method: Parameters<AgentService['request']>[0]['method'], params: unknown) =>
    service.request({ kind: 'request', id: ++id, method, params })
  const params = { target, before: null, limit: 80, sourceRevision: null, windowed: true, liveProbes: [] }
  await expect(request('session.history.page', params)).rejects.toThrow()
  expect(source).not.toHaveBeenCalled()
  await expect(request('conversation.select', { target, viewEpoch: 1 })).resolves.toMatchObject({ phase: 'accepted' })
  const preview = await request('session.history.page', { ...params, windowPreview: true, windowKeys: [] }) as NativeHistoryPageResponse
  expect(preview.windowPreview).toBe(true)
  expect(preview.page.entries).toHaveLength(80)
  const held = preview.rowKeys
  const verified = await request('session.history.page', { ...params, windowKeys: held }) as NativeHistoryPageResponse
  expect(verified.page.entries).toEqual([])
  expect(verified.rowKeys).toEqual(held)
  const overlap = await request('session.history.page', { ...params, before: 130,
    windowKeys: held, sourceRevision: verified.sourceRevision }) as NativeHistoryPageResponse
  expect(overlap.page.entries.map(e => e.id)).toEqual(Array.from({ length: 40 }, (_, i) => `u${i + 50}`))
  expect(overlap.rowKeys?.slice(40)).toEqual(held?.slice(0, 40))
  const tail = await request('session.history.page', params) as NativeHistoryPageResponse
  expect(tail.transfer).toBeUndefined()
  expect(tail.page).toMatchObject({ start: 90, end: 170, total: 170 })
  expect(tail.page.entries[0]!.id).toBe('u90')
  const index = { target, windowed: true, sourceRevision: tail.sourceRevision }
  await expect(request('session.history.index', index)).resolves.toMatchObject({ indexPage: { start: 0, end: 170, total: 170 } })
  const jump = await request('session.history.page', { ...params, ...index, before: 85 }) as NativeHistoryPageResponse
  expect(jump.page).toMatchObject({ start: 5, end: 85, total: 170 })
  expect(jump.page.entries[0]!.id).toBe('u5')
  expect(JSON.stringify(jump).length).toBeGreaterThan(1024 * 1024)
  const dense = await request('session.history.page', { ...params, ...index, before: 125, windowKeys: [] }) as NativeHistoryPageResponse
  const delta = await request('session.history.page', { ...params, ...index, before: 85, windowKeys: dense.rowKeys }) as NativeHistoryPageResponse
  const bytes = (value: NativeHistoryPageResponse) => Buffer.byteLength(encodedHistoryPages.get(value)!.plain)
  expect(delta.page.entries).toHaveLength(40)
  expect(bytes(delta)).toBeLessThan(bytes(jump) * 0.51)
  await expect(request('session.history.page', { ...params, before: 85, sourceRevision: 'stale' }))
    .resolves.toMatchObject({ sourceInvalidated: true })
  await expect(request('session.history.index', { ...index, target: { ...target, selectionRevision: 6 } })).rejects.toThrow()
  const large = { ...branch[169]!, type: 'message' as const,
    message: { role: 'user' as const, content: 'y'.repeat(1024 * 1024), timestamp: 170 } }
  const receipt = { type: 'custom' as const, id: 'receipt', parentId: large.id, timestamp: large.timestamp, customType: 'fixture' }
  const appended = [...branch.slice(0, 169), large, receipt]
  source.mockResolvedValue({ sessionId: target.sessionId, entries: appended, branch: appended, contextEntries: appended,
    leafId: receipt.id, sourceRevision: 'new-tail', immutableEntries: true })
  await expect(request('session.history.page', params)).resolves.toMatchObject({
    page: { start: 169, end: 171, entries: [{ id: large.id }, { id: receipt.id }] }
  })
  source.mockRestore()
})

async function frozenHistory() {
  const getReader = await useActualReader()
  const { service } = await fixture(false)
  const branch = Object.freeze(['root', 'leaf'].map<NativeHistorySourceSnapshot['branch'][number]>((id, i) => ({
    type: 'message', id, parentId: i ? 'root' : null, timestamp: '2026-01-01T00:00:00.000Z',
    message: { role: 'user', content: id, timestamp: 1 + i }
  })))
  const source = vi.spyOn(AgentBridge.prototype, 'getSessionHistorySnapshot').mockResolvedValue(Object.freeze({
    sessionId: target.sessionId, entries: branch, branch, contextEntries: Object.freeze(branch.slice(-1)),
    leafId: 'leaf', sourceRevision: 'private-frozen', immutableEntries: true
  }))
  let id = 0
  const request = (method: Parameters<AgentService['request']>[0]['method'], params: unknown) =>
    service.request({ kind: 'request', id: ++id, method, params })
  const viewEpoch = 1
  const select = (scope = target) => request('conversation.select', { target: scope, viewEpoch })
  await expect(select()).resolves.toMatchObject({ phase: 'accepted' })
  const context = await request('session.history.page', { target, before: null, limit: null, sourceRevision: null,
    context: true, transfer: { snapshotId: null, offset: 0, baseRevision: null } }) as NativeHistoryPageResponse
  expect(context).toMatchObject({ context: true, transfer: { total: 2, done: false }, page: { entries: [{ id: 'leaf' }] } })
  const { sourceRevision, transfer } = context
  const pinned = { target, sourceRevision, snapshotId: transfer!.snapshotId }

  // Hold projection inside the actual reader after Context has pinned the branch.
  const actual = getReader() as unknown as Record<'contextById' | 'derive', (...args: unknown[]) => Promise<unknown>>
  const hold = (step: keyof typeof actual) => {
    const entered = deferred<void>(), release = deferred<void>()
    const original = actual[step].bind(actual)
    vi.spyOn(actual, step).mockImplementationOnce(async (...args) => {
      entered.resolve()
      await release.promise
      return original(...args)
    })
    return { entered: entered.promise, release: release.resolve }
  }
  const heldIndex = hold('contextById'), heldBody = hold('derive')
  const index = request('session.history.index', pinned)
  const readBody = (offset: number, limit: number | null) => request('session.history.page', { target, before: null, limit, sourceRevision,
    transfer: { snapshotId: pinned.snapshotId, offset, baseRevision: null } }) as Promise<NativeHistoryPageResponse>
  const body = readBody(0, 1)
  const reached = (entered: Promise<void>, work: Promise<unknown>) => Promise.race([entered,
    work.then(() => { throw new Error('History settled before the held projection') })])
  const drain = () => { heldIndex.release(); heldBody.release(); return Promise.allSettled([index, body]) }
  try { await Promise.all([reached(heldIndex.entered, index), reached(heldBody.entered, body)]) }
  catch (error) { await drain(); throw error }
  return { service, request, select, viewEpoch, context, pinned, index, readBody, body, heldIndex, heldBody, drain, source }
}

it.each(['accepted', 'preparation-failed'] as const)('keeps the frozen index and body live across an explicit Stop (%s)', async outcome => {
  const h = await frozenHistory()
  const state = vi.spyOn(AgentBridge.prototype, 'getNativeConversationState')
    .mockRejectedValue(new Error('Fixture state read failed'))
  const abort = vi.spyOn(AgentBridge.prototype, 'abortNativeConversation').mockResolvedValue(undefined)
  if (outcome === 'preparation-failed') abort.mockRejectedValueOnce(new Error('Fixture abort rejected'))
  try {
    await expect(h.request('conversation.abort', { target })).resolves.toMatchObject(outcome === 'accepted'
      ? { target, phase: 'accepted' } : { target, phase: 'not-sent', errorCode: outcome })
    expect(state).not.toHaveBeenCalled()
    expect(abort).toHaveBeenCalledExactlyOnceWith(target, undefined)
    if (outcome === 'preparation-failed') {
      await expect(h.request('conversation.abort', { target })).resolves.toMatchObject({ target, phase: 'accepted' })
      expect(abort).toHaveBeenCalledTimes(2)
    }
    expect(() => historyPublications.get(h.context)!.current()).not.toThrow()
    h.heldIndex.release()
    const index = await h.index as object
    expect(index).toMatchObject({ target, sourceRevision: h.pinned.sourceRevision, index: { leafId: 'leaf', totalEntries: 2,
      landmarks: [{ entryId: 'root' }, { entryId: 'leaf' }] } })
    const indexPublication = historyPublications.get(index)!
    expect(indexPublication).not.toBe(historyPublications.get(h.context))
    h.heldBody.release()
    const body = await h.body
    expect(body).toMatchObject({ target, sourceRevision: h.pinned.sourceRevision,
      transfer: { snapshotId: h.pinned.snapshotId, next: 1, total: 2, done: false }, page: { entries: [{ id: 'root' }] } })
    const last = await h.readBody(body.transfer!.next, null)
    expect(last).toMatchObject({ target, sourceRevision: h.pinned.sourceRevision,
      transfer: { snapshotId: h.pinned.snapshotId, next: 2, total: 2, done: true }, page: { entries: [{ id: 'leaf' }] } })
    expect(() => indexPublication.current()).not.toThrow()
    const bodyPublication = historyPublications.get(last)!
    bodyPublication.publishedLast()
    expect(bodyPublication.reusable()).toBe(true)
    const guard = reader.page.mock.calls[0]![1]
    expect(reader.index.mock.calls[0]![1]).toBe(guard)
    expect(reader.page.mock.calls.map(call => call[1])).toEqual([guard, guard, guard])
    expect(h.source).toHaveBeenCalledOnce()
  } finally { await h.drain() }
})

it.each(['A → B → A', 'effect.take', 'document close'] as const)('rejects late frozen index and body after %s', async retirement => {
  const h = await frozenHistory()
  try {
    if (retirement === 'A → B → A') {
      await expect(h.select({ ...target, sessionPath: '/exact/sdk/sessions/b.jsonl', sessionId: 'b',
        selectionRevision: target.selectionRevision + 1 })).resolves.toMatchObject({ phase: 'accepted' })
      await expect(h.select({ ...target, selectionRevision: target.selectionRevision + 2 })).resolves.toMatchObject({ phase: 'accepted' })
    } else if (retirement === 'effect.take') {
      // Stub the Bridge's deletion receipt only; the real effect path adopts the empty draft.
      vi.spyOn(AgentBridge.prototype, 'listSessions').mockResolvedValue([{ projectCwd: target.cwd, path: target.sessionPath,
        id: target.sessionId, timestamp: '2026-01-01T00:00:00.000Z', mtime: 0, messageCount: 2, preview: '' }])
      vi.spyOn(AgentBridge.prototype, 'captureNativeSessionIntent').mockImplementation((_target, _owner, guard) => {
        guard()
        return { forkPoints: vi.fn(), rename: vi.fn(), mutate: async (_operation, _intent, hooks) => {
          hooks.beforeMutation(); hooks.committed(); hooks.newDraft?.(target.cwd); hooks.completed()
        } }
      })
      const selection = { selectionEpoch: h.viewEpoch, selectionIntent: target.selectionRevision }
      const { payload } = await h.request('business.request', { domain: 'sessions', operation: 'delete', target, intentRevision: 1,
        args: { ...selection, confirmed: true } }) as { payload: NativeP4SessionMutationReceipt }
      expect(payload).toMatchObject({ phase: 'accepted', effect: { kind: 'new-draft' } })
      const { effectId, adoptedTarget } = payload.effect!
      await expect(h.request('business.request', { domain: 'sessions', operation: 'effect.take', target, intentRevision: 2,
        args: { ...selection, effectId, target: adoptedTarget, viewEpoch: h.viewEpoch, rootEmpty: true, draftRevision: 0 } }))
        .resolves.toMatchObject({ payload: { phase: 'taken', target: adoptedTarget } })
    } else h.service.notifyNativeDocumentClosed()
    expect(() => historyPublications.get(h.context)!.current()).toThrow()
    expect((await h.drain()).map(result => result.status)).toEqual(['rejected', 'rejected'])
  } finally { await h.drain() }
})

it('releases the actual SDK tree and baseline on A → empty draft → delete A, and keeps B warm when deleting other A', async () => {
  const getReader = await useActualReader()
  const { service, paths } = await fixture(false)
  const cwd = roots.at(-1)!
  const bucket = sessionDiscoveryDirectory(cwd, paths.sdkAgentDir)
  await mkdir(bucket, { recursive: true })
  const a = { ...target, cwd, sessionPath: join(bucket, 'a.jsonl') }
  const b = { ...a, sessionPath: join(bucket, 'b.jsonl'), sessionId: 'b', selectionRevision: a.selectionRevision + 2 }
  const draft = { cwd, sessionId: null, sessionPath: null, selectionRevision: a.selectionRevision + 1 }
  const save = (t: typeof a) => {
    const timestamp = '2026-01-01T00:00:00.000Z'
    return writeFile(t.sessionPath, [
      { type: 'session', version: CURRENT_SESSION_VERSION, id: t.sessionId, timestamp, cwd },
      { type: 'message', id: 'root', parentId: null, timestamp, message: { role: 'user', content: 'fixture' } },
      { type: 'message', id: 'leaf', parentId: 'root', timestamp, message: { role: 'user', content: 'second turn' } }
    ].map(value => JSON.stringify(value)).join('\n') + '\n')
  }
  const source = vi.spyOn(AgentBridge.prototype, 'getSessionHistorySnapshot')
  // The test exercises real unlink and SDK reads; ledger admission is separate.
  vi.spyOn(UsageLedger.prototype, 'captureSession').mockResolvedValue(undefined)
  let id = 0
  const select = (target: typeof a | typeof draft) => service.request({ kind: 'request', id: ++id, method: 'conversation.select', params: { target } })
  const read = (target: typeof a, baseRevision: string | null = null, limit = 200) => service.request({
    kind: 'request', id: ++id, method: 'session.history.page', params: {
      target, limit, before: null, sourceRevision: null, transfer: { snapshotId: null, offset: 0, baseRevision }
    }
  }) as Promise<{ sourceRevision: string; transfer: { baseRevision: string | null; done: boolean; prefix: number } }>
  const complete = async (target: typeof a, baseRevision: string | null = null) => {
    const response = await read(target, baseRevision)
    expect(response.transfer.done).toBe(true)
    historyPublications.get(response)!.publishedLast()
    return response
  }
  await save(a)
  await select(a)
  expect(reader.construct).not.toHaveBeenCalled()
  await complete(a)
  const actual = getReader() as unknown as {
    sdkSelection: { current: boolean; key: string | null }; completion: { base?: { snapshot: object } }; transfer?: object
  }
  const selectionA = actual.sdkSelection
  expect(actual.completion.base?.snapshot).toBeDefined()
  const partial = await read(a, null, 1)
  expect(partial.transfer.done).toBe(false)
  expect(actual.transfer).toBeDefined()
  await select(draft)
  expect(selectionA.current).toBe(false)
  expect(actual.sdkSelection.key).toBeNull()
  expect(actual.completion.base).toBeUndefined()
  expect(actual.transfer).toBeUndefined()
  expect(() => historyPublications.get(partial)!.current()).toThrow()
  expect(source).toHaveBeenCalledTimes(2)

  const bridge = source.mock.contexts[0] as AgentBridge
  const bridgeCache = bridge as unknown as {
    sessionManagers: Map<string, SessionManager>; branchMemberships: WeakMap<SessionManager, unknown>
  }
  const managerA = bridgeCache.sessionManagers.get(a.sessionPath)!
  await bridge.deleteSession(a.sessionPath)
  expect(bridgeCache.branchMemberships.has(managerA)).toBe(false)
  expect(bridgeCache.sessionManagers.has(a.sessionPath)).toBe(false)

  await save({ ...a, sessionId: 'second-a' })
  await save(b)
  await select(b)
  const firstB = await complete(b)
  const baselineB = actual.completion.base!
  const managerB = bridgeCache.sessionManagers.get(b.sessionPath)!
  const membershipB = bridgeCache.branchMemberships.get(managerB)
  await select({ ...b })
  await bridge.deleteSession(a.sessionPath)
  expect(actual.completion.base).toBe(baselineB)
  expect(bridgeCache.branchMemberships.get(managerB)).toBe(membershipB)
  expect((await complete(b, firstB.sourceRevision)).transfer).toMatchObject({ baseRevision: firstB.sourceRevision, prefix: 2 })
  expect(actual.completion.base?.snapshot).toBe(baselineB.snapshot)
})

it('keeps the original interactive read pending through selection and document retirement', async () => {
  const getReader = await useActualReader()
  const { service } = await fixture(false)
  const a = target
  const b = { ...a, sessionPath: '/exact/sdk/sessions/b.jsonl', sessionId: 'b', selectionRevision: a.selectionRevision + 1 }
  const sourceA = deferred<NativeHistorySourceSnapshot & { contextEntries: [] }>()
  const entered = deferred<void>()
  const snapshot = (sessionId: string): NativeHistorySourceSnapshot & { contextEntries: [] } => ({ sessionId, entries: [], branch: [], contextEntries: [],
    leafId: null, sourceRevision: `private-${sessionId}`, immutableEntries: true })
  vi.spyOn(AgentBridge.prototype, 'getSessionHistorySnapshot').mockImplementation((path, guard) => {
    guard?.()
    if (path === b.sessionPath) return Promise.resolve(snapshot(b.sessionId))
    entered.resolve()
    return sourceA.promise
  })
  let id = 0
  const select = (target: typeof a) => service.request({ kind: 'request', id: ++id, method: 'conversation.select', params: { target } })
  const read = (target: typeof a) => service.request({ kind: 'request', id: ++id, method: 'session.history.page', params: {
    target, limit: 200, before: null, sourceRevision: null, transfer: { snapshotId: null, offset: 0, baseRevision: null }
  } })
  await select(a)
  const old = expect(read(a)).rejects.toThrow()
  try {
    await entered.promise
    await select(b)
    await expect(read(b)).resolves.toMatchObject({ sourceRevision: 'private-b' })
    const actual = getReader() as unknown as {
      pending: Set<Promise<unknown>>; sdkSelection: { current: boolean; key: string | null }; completion: { pending?: object }
    }
    expect(actual.pending.size).toBe(1)
    const selectionB = actual.sdkSelection
    expect(selectionB.current).toBe(true)
    expect(actual.completion.pending).toBeDefined()
    service.notifyNativeDocumentClosed()
    expect(selectionB.current).toBe(false)
    expect(actual.sdkSelection.key).toBeNull()
    expect(actual.completion.pending).toBeUndefined()
    let closed = false
    const closing = service.shutdown().then(() => { closed = true })
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(closed).toBe(false)
    sourceA.resolve(snapshot(a.sessionId))
    await old
    await closing
    expect(actual.pending.size).toBe(0)
    expect(actual.completion.pending).toBeUndefined()
  } finally { sourceA.resolve(snapshot(a.sessionId)) }
})

it('retires the reader and rejects late owner results while draining pending reads', async () => {
  const { service } = await fixture()
  const entered = deferred<void>()
  const read = deferred<unknown>()
  let guard!: () => void
  reader.page.mockImplementation((_params, assertCurrent) => { guard = assertCurrent; entered.resolve(); return read.promise })
  const operation = service.request({ kind: 'request', id: 1, method: 'session.history.page', params: pageParams })
  const rejected = expect(operation).rejects.toThrow()
  await entered.promise
  service.retire()
  expect(reader.retire).toHaveBeenCalled()
  expect(() => guard()).toThrow('retired')
  let closed = false
  const closing = service.shutdown().then(() => { closed = true })
  await new Promise<void>(resolve => setImmediate(resolve))
  expect(closed).toBe(false)
  await expect(service.request({ kind: 'request', id: 2, method: 'session.history.index', params: indexParams })).rejects.toThrow('retired')
  expect(reader.index).not.toHaveBeenCalled()
  read.resolve({ target, sourceRevision: 'late' })
  await rejected
  await closing
})

it('waits for actual reader shutdown and reports unknown close without retry', async () => {
  const { service } = await fixture()
  reader.index.mockResolvedValue({ target, sourceRevision: 'receipt', index: {} })
  await service.request({ kind: 'request', id: 1, method: 'session.history.index', params: indexParams })
  const close = deferred<void>()
  const entered = deferred<void>()
  reader.shutdown.mockImplementation(() => { entered.resolve(); return close.promise.then(() => { throw new Error('reader FD close unknown') }) })
  const closing = service.shutdown()
  const rejected = expect(closing).rejects.toThrow('shutdown unverified')
  await entered.promise
  await expect(service.request({ kind: 'request', id: 2, method: 'control.status', params: null })).rejects.toThrow('retired')
  close.resolve()
  await rejected
  expect(service.shutdown()).toBe(closing)
  expect(reader.shutdown).toHaveBeenCalledTimes(1)
})

it('keeps ordinary service status compatible and propagates history failures without fallback or retry', async () => {
  const { service } = await fixture(false)
  await expect(service.request({ kind: 'request', id: 1, method: 'control.status', params: null }))
    .resolves.toMatchObject({ agentEnabled: true, methods: [...AGENT_METHODS] })
  expect(reader.construct).not.toHaveBeenCalled()
  reader.page.mockRejectedValue(new Error('history source changed'))
  await expect(service.request({ kind: 'request', id: 2, method: 'session.history.page', params: pageParams }))
    .rejects.toThrow('history source changed')
  expect(reader.page).toHaveBeenCalledTimes(1)
})

it('uses SDK identity for unbound Send and Resume, including changes at the same selection revision', async () => {
  const { service } = await fixture(false)
  const cwd = roots.at(-1)!
  const existing = { ...target, cwd, sessionPath: join(cwd, 'session.jsonl') }
  const timestamp = '2026-01-01T00:00:00.000Z'
  const header = { type: 'session', version: CURRENT_SESSION_VERSION, cwd, id: existing.sessionId, timestamp }
  const turn = { type: 'message', id: 'leaf', parentId: 'absent-parent', timestamp,
    message: { role: 'user', content: 'fixture' } }
  const save = async (h: typeof header, t: unknown = turn) => {
    const replacement = join(cwd, 'replacement.jsonl')
    await writeFile(replacement, `${JSON.stringify(h)}\n${JSON.stringify(t)}\n`)
    await rename(replacement, existing.sessionPath)
  }
  const prototype = AgentBridge.prototype as unknown as { ensureActiveBackend(): Promise<never> }
  const start = vi.spyOn(prototype, 'ensureActiveBackend').mockRejectedValue(new Error('stop at startup boundary'))
  const prepare = vi.spyOn(AgentBridge.prototype, 'prepareNativeConversation')
  const open = vi.spyOn(SessionManager, 'open')
  const branch = vi.spyOn(SessionManager.prototype, 'getBranch')
  let id = 0
  const select = (target: typeof existing) => service.request({ kind: 'request', id: ++id, method: 'conversation.select', params: { target } })
  const send = (target: typeof existing) => service.request({ kind: 'request', id: ++id, method: 'conversation.send',
    params: { target, message: 'fixture', mode: 'build', kind: 'send' } })
  const resume = (target: typeof existing, expectedLeafId = 'leaf') => service.request({ kind: 'request', id: ++id,
    method: 'conversation.resume', params: { target, expectedLeafId } })
  try {
    // Let the SDK interpret the header version and incomplete ancestry.
    await save({ ...header, version: CURRENT_SESSION_VERSION + 1 })
    await select(existing)
    await expect(send(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    expect(start).toHaveBeenCalledOnce()
    await expect(send(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    expect(start).toHaveBeenCalledTimes(2)
    expect(open).toHaveBeenCalledOnce()

    // Each request reads the current source even though selection did not change.
    await rm(existing.sessionPath)
    await expect(send(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    await writeFile(existing.sessionPath, '')
    await expect(resume(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    await save({ ...header, cwd: join(cwd, 'different-project') })
    await expect(send(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    await save({ ...header, id: 'different-session' })
    await expect(resume(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    expect(start).toHaveBeenCalledTimes(2)

    await save({ ...header, version: 1, cwd: `${cwd}/.` }, { type: turn.type, timestamp, message: turn.message })
    await expect(send(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    expect(start).toHaveBeenCalledTimes(3)
    const migrated = open.mock.results.at(-1)?.value as SessionManager
    const leaf = migrated.getLeafId()
    expect(leaf).toEqual(expect.any(String))
    await expect(resume(existing, 'obsolete-leaf')).resolves.toMatchObject({ phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(start).toHaveBeenCalledTimes(4)
    expect(prepare).toHaveBeenLastCalledWith(existing, expect.any(Function), { resume: true })
    expect(branch).toHaveBeenCalled()
    expect(reader.construct).not.toHaveBeenCalled()

    // Restore mtime after an in-place same-size rewrite. History and input
    // admission must observe the same replacement without reparsing it twice.
    const bridge = prepare.mock.contexts[0] as AgentBridge
    const fixed = new Date(timestamp)
    const rewrite = async (id: string) => {
      await writeFile(existing.sessionPath, `${JSON.stringify(header)}\n${JSON.stringify({ ...turn, parentId: null, id })}\n`)
      await utimes(existing.sessionPath, fixed, fixed)
    }
    await rewrite('one')
    const first = await bridge.getSessionHistorySnapshot(existing.sessionPath)
    const stamp = await lstat(existing.sessionPath, { bigint: true })
    await vi.waitFor(async () => {
      await rewrite('two')
      const next = await lstat(existing.sessionPath, { bigint: true })
      expect([next.ino, next.size, next.mtimeNs]).toEqual([stamp.ino, stamp.size, stamp.mtimeNs])
      expect(next.ctimeNs).not.toBe(stamp.ctimeNs)
    })
    const second = await bridge.getSessionHistorySnapshot(existing.sessionPath)
    expect([first.leafId, second.leafId]).toEqual(['one', 'two'])
    expect(second.sourceRevision).not.toBe(first.sourceRevision)
    const opens = open.mock.calls.length
    await expect(resume(existing, 'one')).resolves.toMatchObject({ phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(start).toHaveBeenCalledTimes(5)
    expect(open).toHaveBeenCalledTimes(opens)
  } finally {
    for (const spy of [start, prepare, open, branch]) spy.mockRestore()
  }
})
