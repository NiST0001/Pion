import { lstat, mkdtemp, rename, rm, utimes, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { CURRENT_SESSION_VERSION, SessionManager } from '@earendil-works/pi-coding-agent'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { openAgentService, type AgentService } from '../../../../src/host/agent-service'
import { AGENT_METHODS, parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { AGENT_READ_ONLY_METHODS } from '../../../../src/host/agent-read-only'

const reader = vi.hoisted(() => ({ construct: vi.fn(), page: vi.fn(), index: vi.fn(), retire: vi.fn(), shutdown: vi.fn() }))
vi.mock('../../../../src/host/native/conversation/history-reader', () => ({ NativeHistoryReader: class {
  constructor(root: string) { reader.construct(root) }
  page = reader.page
  index = reader.index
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
  expect(reader.page).toHaveBeenCalledWith(pageParams, expect.any(Function))
  expect(reader.index).toHaveBeenCalledWith(indexParams, expect.any(Function))
  await expect(lstat(paths.nodeExecutable)).rejects.toMatchObject({ code: 'ENOENT' })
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
  const start = vi.spyOn(AgentBridge.prototype, 'start').mockRejectedValue(new Error('stop at startup boundary'))
  const prepare = vi.spyOn(AgentBridge.prototype, 'prepareNativeConversation').mockImplementation(async (_target, guard, resume) => {
    guard(); resume?.markInvoked()
    return { sessionId: existing.sessionId, sessionFile: existing.sessionPath, isStreaming: false, messageCount: 1,
      liveState: { cwd, sessionPath: existing.sessionPath, backendId: 'fixture', revision: 1, events: [] } }
  })
  const open = vi.spyOn(SessionManager, 'open')
  const entries = vi.spyOn(SessionManager.prototype, 'getEntries')
  const entry = vi.spyOn(SessionManager.prototype, 'getEntry')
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
    expect(open).toHaveBeenCalledOnce()
    expect(await lstat(existing.sessionPath)).toHaveProperty('size', 0)
    await save({ ...header, cwd: join(cwd, 'different-project') })
    await expect(send(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    await save({ ...header, id: 'different-session' })
    await expect(resume(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    expect(start).toHaveBeenCalledTimes(2)
    expect(prepare).not.toHaveBeenCalled()

    await save({ ...header, version: 1, cwd: `${cwd}/.` }, { type: turn.type, timestamp, message: turn.message })
    await expect(send(existing)).resolves.toMatchObject({ phase: 'not-sent' })
    expect(start).toHaveBeenCalledTimes(3)
    const migrated = open.mock.results.at(-1)?.value as SessionManager
    const leaf = migrated.getLeafId()
    expect(leaf).toEqual(expect.any(String))
    await expect(resume(existing, leaf!)).resolves.toMatchObject({ phase: 'accepted' })
    expect(prepare).toHaveBeenCalledExactlyOnceWith(existing, expect.any(Function), expect.objectContaining({ expectedLeafId: leaf }))
    expect(entries).not.toHaveBeenCalled()
    expect(entry).not.toHaveBeenCalled()
    expect(branch).not.toHaveBeenCalled()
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
    await bridge.validateNativeConversationSource(existing, () => {})
    expect(open).toHaveBeenCalledTimes(opens)
  } finally {
    for (const spy of [start, prepare, open, entries, entry, branch]) spy.mockRestore()
  }
})
