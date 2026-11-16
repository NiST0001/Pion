import { lstat, mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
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
  return { service, paths, marker: join(paths.userData, '.pion-profile-writer.lock') }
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

it('retires the reader and rejects late owner results while pending reads hold the marker', async () => {
  const { service, marker } = await fixture()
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
  await expect(lstat(marker)).resolves.toBeDefined()
  expect(closed).toBe(false)
  await expect(service.request({ kind: 'request', id: 2, method: 'session.history.index', params: indexParams })).rejects.toThrow('retired')
  expect(reader.index).not.toHaveBeenCalled()
  read.resolve({ target, sourceRevision: 'late' })
  await rejected
  await closing
  await expect(lstat(marker)).rejects.toMatchObject({ code: 'ENOENT' })
})

it('waits for actual reader shutdown and retains the marker on unknown close without retry', async () => {
  const { service, marker } = await fixture()
  reader.index.mockResolvedValue({ target, sourceRevision: 'receipt', index: {} })
  await service.request({ kind: 'request', id: 1, method: 'session.history.index', params: indexParams })
  const close = deferred<void>()
  const entered = deferred<void>()
  reader.shutdown.mockImplementation(() => { entered.resolve(); return close.promise.then(() => { throw new Error('reader FD close unknown') }) })
  const closing = service.shutdown()
  const rejected = expect(closing).rejects.toThrow('shutdown unverified')
  await entered.promise
  await expect(lstat(marker)).resolves.toBeDefined()
  close.resolve()
  await rejected
  await expect(lstat(marker)).resolves.toBeDefined()
  await expect(service.shutdown()).rejects.toThrow('shutdown unverified')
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
