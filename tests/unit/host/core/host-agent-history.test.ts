import { lstat, mkdir, mkdtemp, rename, rm, utimes, writeFile } from 'node:fs/promises'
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
import { historyPublications } from '../../../../src/host/native/conversation/history-transfer'
import type { NativeHistoryReader, NativeHistorySource, NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'

const reader = vi.hoisted(() => ({ construct: vi.fn(), page: vi.fn(), index: vi.fn(), selectSdkSource: vi.fn(), retire: vi.fn(), shutdown: vi.fn() }))
vi.mock('../../../../src/host/native/conversation/history-reader', () => ({ NativeHistoryReader: class {
  constructor(root: string, source?: unknown) {
    if (source) reader.construct(root, source)
    else reader.construct(root)
  }
  page = reader.page
  index = reader.index
  selectSdkSource = reader.selectSdkSource
  retire = reader.retire
  shutdown = reader.shutdown
} }))

const roots: string[] = []
const services: AgentService[] = []
const target = { cwd: '/exact/worktree', sessionPath: '/exact/sdk/sessions/session.jsonl', sessionId: 'real-session', selectionRevision: 7 }
const pageParams = { target, before: 4, limit: 2, sourceRevision: 'opaque-source' }
const indexParams = { target, sourceRevision: null }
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
  expect(() => parseAgentRequest(frame('session.history.page', { ...pageParams, limit: 201 }))).toThrow()
  expect(() => parseAgentRequest(frame('session.history.index', { ...indexParams, backendId: 'forged' }))).toThrow()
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
  paths.sdkAgentDir = '/later-untrusted-root'
  const pageResult = { target, sourceRevision: 'receipt', page: { entries: [] } }
  const indexResult = { target, sourceRevision: 'receipt', index: { userEntries: [] } }
  reader.page.mockResolvedValue(pageResult)
  reader.index.mockResolvedValue(indexResult)
  await expect(service.request({ kind: 'request', id: 3, method: 'session.history.page', params: pageParams })).resolves.toBe(pageResult)
  await expect(service.request({ kind: 'request', id: 4, method: 'session.history.index', params: indexParams })).resolves.toBe(indexResult)
  expect(reader.construct).toHaveBeenCalledTimes(1)
  expect(reader.construct).toHaveBeenCalledWith(expect.stringMatching(/\/fixed-sdk$/))
  expect(reader.page).toHaveBeenCalledWith(pageParams, expect.any(Function), undefined)
  expect(reader.index).toHaveBeenCalledWith(indexParams, expect.any(Function))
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
    expect(() => guard()).not.toThrow()
    const readSource = reader.construct.mock.calls[0]![1] as (path: string, check: () => void) => Promise<unknown>
    await expect(readSource(target.sessionPath, guard)).resolves.toBe(snapshot)
    expect(source).toHaveBeenCalledWith(target.sessionPath, guard)
    await service.request({ kind: 'request', id: 4, method: 'conversation.select',
      params: { target: { ...target, selectionRevision: target.selectionRevision + 1 } } })
    expect(() => guard()).toThrow()
    await expect(service.request({ kind: 'request', id: 5, method: 'session.history.page', params })).rejects.toThrow()
    expect(reader.page).toHaveBeenCalledTimes(2)
  } finally { source.mockRestore() }
})

async function useActualReader() {
  const { NativeHistoryReader: ActualReader } = await vi.importActual<typeof import('../../../../src/host/native/conversation/history-reader')>(
    '../../../../src/host/native/conversation/history-reader')
  let actual!: NativeHistoryReader
  reader.construct.mockImplementation((root: string, source: NativeHistorySource) => { actual = new ActualReader(root, source) })
  reader.selectSdkSource.mockImplementation((...args: Parameters<NativeHistoryReader['selectSdkSource']>) => actual.selectSdkSource(...args))
  reader.page.mockImplementation((...args: Parameters<NativeHistoryReader['page']>) => actual.page(...args))
  reader.retire.mockImplementation(() => actual.retire())
  reader.shutdown.mockImplementation(() => actual.shutdown())
  return () => actual
}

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
  const actual = getReader() as unknown as { cachedSdkSnapshot?: object; completion: { base?: object }; transfer?: object }
  expect(actual.cachedSdkSnapshot).toBeDefined()
  expect(actual.completion.base).toBeDefined()
  const partial = await read(a, null, 1)
  expect(partial.transfer.done).toBe(false)
  expect(actual.transfer).toBeDefined()
  await select(draft)
  expect(actual.cachedSdkSnapshot).toBeUndefined()
  expect(actual.completion.base).toBeUndefined()
  expect(actual.transfer).toBeUndefined()
  expect(() => historyPublications.get(partial)!.current()).toThrow()
  expect(source).toHaveBeenCalledTimes(2)

  const bridge = source.mock.contexts[0] as AgentBridge
  await bridge.deleteSession(a.sessionPath)
  const bridgeCache = bridge as unknown as { historyMembership?: object }
  expect(bridgeCache.historyMembership).toBeUndefined()
  expect(actual.cachedSdkSnapshot).toBeUndefined()

  await save({ ...a, sessionId: 'second-a' })
  await save(b)
  await select(b)
  const firstB = await complete(b)
  const cacheB = actual.cachedSdkSnapshot
  const baselineB = actual.completion.base
  const membershipB = bridgeCache.historyMembership
  await select({ ...b })
  await bridge.deleteSession(a.sessionPath)
  expect(actual.cachedSdkSnapshot).toBe(cacheB)
  expect(actual.completion.base).toBe(baselineB)
  expect(bridgeCache.historyMembership).toBe(membershipB)
  expect((await complete(b, firstB.sourceRevision)).transfer).toMatchObject({ baseRevision: firstB.sourceRevision, prefix: 2 })
  expect(actual.cachedSdkSnapshot).toBe(cacheB)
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
    const actual = getReader() as unknown as { pending: Set<Promise<unknown>>; cachedSdkSnapshot?: { source: NativeHistorySourceSnapshot } }
    expect(actual.pending.size).toBe(1)
    expect(actual.cachedSdkSnapshot?.source.sessionId).toBe('b')
    service.notifyNativeDocumentClosed()
    expect(actual.cachedSdkSnapshot).toBeUndefined()
    let closed = false
    const closing = service.shutdown().then(() => { closed = true })
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(closed).toBe(false)
    sourceA.resolve(snapshot(a.sessionId))
    await old
    await closing
    expect(actual.pending.size).toBe(0)
    expect(actual.cachedSdkSnapshot).toBeUndefined()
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
