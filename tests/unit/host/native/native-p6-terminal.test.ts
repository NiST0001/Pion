import { afterEach, expect, it, vi } from 'vitest'
import { resolve } from 'node:path'
import { realpath } from 'node:fs/promises'
import { AGENT_FRAME_BYTES, agentResponseBytes } from '../../../../src/host/frame-codec'
import { TerminalService } from '../../../../src/main/terminal-service'
import { createNativeP6TerminalDomain } from '../../../../src/host/native/business/terminal'
import { parseNativeTerminalInput, type NativeTerminalResponse } from '../../../../src/shared/desktop-protocol/native-p6-terminal'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

const mocks = vi.hoisted(() => ({ spawn: vi.fn() }))
vi.mock('node-pty', () => ({ spawn: mocks.spawn }))
vi.mock('node:fs/promises', () => ({
  realpath: vi.fn(async (cwd: string) => cwd), stat: vi.fn(async () => ({ isDirectory: () => true }))
}))
afterEach(() => { vi.useRealTimers(); vi.clearAllMocks() })
function setup(available = true, loadPty?: () => Promise<typeof import('node-pty')>) {
  const processes: Array<{ data?: (text: string) => void; exit?: (e: { exitCode: number }) => void;
    write: ReturnType<typeof vi.fn>; resize: ReturnType<typeof vi.fn>; kill: ReturnType<typeof vi.fn> }> = []
  mocks.spawn.mockImplementation(() => {
    const p: typeof processes[number] = { write: vi.fn(), resize: vi.fn(), kill: vi.fn() }
    processes.push(p)
    return { ...p, onData: (fn: (text: string) => void) => {
      p.data = fn; return { dispose: () => { p.data = undefined } }
    }, onExit: (fn: (e: { exitCode: number }) => void) => {
      p.exit = fn; return { dispose: () => { p.exit = undefined } }
    } }
  })
  const service = new TerminalService(loadPty)
  const sink = vi.fn()
  service.bindOwner(7, { isDestroyed: () => false, send: sink })
  const assertCwd = vi.fn(async (_cwd: string): Promise<void> => undefined)
  const current = vi.fn()
  const domain = createNativeP6TerminalDomain({ service, available, ownerId: 7, assertCurrent: current, assertCwd })
  const context: NativeBusinessContext = { ownerId: 7, target: null, intentRevision: 1, assertCurrent: current }
  const call = async (op: string, args: unknown = {}, ctx = context): Promise<NativeTerminalResponse> =>
    await domain.execute(op, args, ctx) as NativeTerminalResponse
  const open = async (name = 'project') => {
    const response = await call('open', { cwd: resolve('/', name), cols: 80, rows: 24 })
    if (response.kind !== 'opened') throw new Error('expected opened')
    return response.terminal
  }
  return { service, domain, context, call, open, processes, sink, assertCwd, current }
}

it('keeps snapshot/read cold and binds only real cwd after the authorization guard', async () => {
  const h = setup()
  expect(await h.call('snapshot')).toEqual({ kind: 'snapshot', available: true, terminals: [] })
  await expect(h.call('read', { terminalId: 'missing', after: 0 })).rejects.toThrow()
  expect(mocks.spawn).not.toHaveBeenCalled()
  const canonical = resolve('/canonical')
  vi.mocked(realpath).mockResolvedValueOnce(canonical)
  const terminal = await h.open()
  expect(h.assertCwd).toHaveBeenCalledWith(canonical)
  expect(terminal.cwd).toBe(canonical)
  expect(mocks.spawn.mock.calls[0][2].cwd).toBe(canonical)
  expect(terminal).not.toHaveProperty('output')
  await h.call('snapshot')
  expect(mocks.spawn).toHaveBeenCalledOnce()
  h.processes[0].exit?.({ exitCode: 0 })
})

it('reports an unconfigured PTY capability without loading it on reads or mutations', async () => {
  const loadPty = vi.fn(async (): Promise<typeof import('node-pty')> => { throw new Error('loader unavailable') })
  const h = setup(false, loadPty)
  expect(await h.call('snapshot')).toEqual({ kind: 'snapshot', available: false, terminals: [] })
  await expect(h.call('read', { terminalId: 'missing', after: 0 })).rejects.toThrow()
  for (const [operation, args] of [
    ['open', { cwd: resolve('/p'), cols: 80, rows: 24 }],
    ['write', { terminalId: 'missing', data: 'x' }],
    ['resize', { terminalId: 'missing', cols: 80, rows: 24 }],
    ['close', { terminalId: 'missing' }]
  ] as const) await expect(h.call(operation, args)).rejects.toThrow(/terminal.unavailable/)
  expect(loadPty).not.toHaveBeenCalled()
  expect(mocks.spawn).not.toHaveBeenCalled()
})

it('keeps empty sequence-zero reads lossless without creating core updates', async () => {
  const h = setup(), terminal = await h.open()
  for (let i = 0; i < 2; i++) expect(await h.call('read', { terminalId: terminal.terminalId, after: 0 })).toMatchObject({
    kind: 'output', sequence: 0, data: '', reset: true, lostOutput: false, cursor: null
  })
  expect(h.sink).not.toHaveBeenCalled()
  h.processes[0].exit?.({ exitCode: 0 })
})

it('projects only consumed fields and accepts long UTF-8 while rejecting malformed input', () => {
  expect(parseNativeTerminalInput('open', { cwd: '/p', cols: 80, rows: 24, command: 'x' })).toEqual({ cwd: '/p', cols: 80, rows: 24 })
  expect(() => parseNativeTerminalInput('snapshot', Object.create({ shell: 'x' }))).toThrow()
  const getter = vi.fn(() => '/p')
  expect(() => parseNativeTerminalInput('open', { get cwd() { return getter() }, cols: 80, rows: 24 })).toThrow()
  expect(getter).not.toHaveBeenCalled()
  expect(() => parseNativeTerminalInput('resize', { terminalId: 'a', cols: 0, rows: 24 })).toThrow()
  expect(() => parseNativeTerminalInput('read', { terminalId: 'a', after: -1 })).toThrow()
  expect(parseNativeTerminalInput('write', { terminalId: 'a', data: '界'.repeat(6000) }).data).toHaveLength(6000)
  for (const data of ['\ud800', '🙂\udfff', '\ud800🙂']) {
    expect(() => parseNativeTerminalInput('write', { terminalId: 'a', data })).toThrow()
  }
  expect(parseNativeTerminalInput('snapshot', { [Symbol('extra')]: 1 })).toEqual({})
})

it('pulls one large real update without dropping suffixes or splitting surrogate pairs', async () => {
  vi.useFakeTimers()
  const h = setup(), terminal = await h.open()
  const size = (payload: NativeTerminalResponse) => agentResponseBytes({
    domain: 'terminal', operation: 'read', target: null, intentRevision: h.context.intentRevision, payload
  })
  const text = '🙂\0\n界'.repeat(145000) + 'last-suffix'
  h.processes[0].data?.(text)
  let response = await h.call('read', { terminalId: terminal.terminalId, after: 0 })
  if (response.kind !== 'output') throw new Error('expected output')
  expect(response.reset).toBe(true)
  expect(response.lostOutput).toBe(false)
  const sequence = response.sequence
  let combined = response.data
  const oldCursor = response.cursor
  expect(oldCursor).not.toBeNull()
  expect(size(response)).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
  expect(size(response)).toBeGreaterThan(AGENT_FRAME_BYTES - 6)
  // New core output cannot replace the immutable continuation currently held.
  h.processes[0].data?.('new-update')
  while (response.cursor) {
    response = await h.call('read', { terminalId: terminal.terminalId, after: 0, cursor: response.cursor })
    if (response.kind !== 'output') throw new Error('expected output')
    expect(response.reset).toBe(false)
    expect(response.sequence).toBe(sequence)
    expect(size(response)).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
    expect(response.data).not.toContain('\ufffd')
    combined += response.data
  }
  expect(combined).toBe(text)
  await expect(h.call('read', { terminalId: terminal.terminalId, after: 0, cursor: oldCursor })).rejects.toThrow(/cursor/)
  response = await h.call('read', { terminalId: terminal.terminalId, after: sequence })
  expect(response).toMatchObject({ kind: 'output', reset: false, lostOutput: false, sequence: sequence + 1, data: 'new-update' })
  h.processes[0].exit?.({ exitCode: 0 })
})

it('packs an exact final frame with a null cursor and no synthetic sequence', async () => {
  vi.useFakeTimers()
  const h = setup(), terminal = await h.open()
  const empty = { kind: 'output', terminalId: terminal.terminalId, sequence: 1, data: '', reset: true, lostOutput: false, exitCode: null, cursor: null }
  const overhead = agentResponseBytes({ domain: 'terminal', operation: 'read', target: null, intentRevision: 1, payload: empty })
  const text = 'x'.repeat(AGENT_FRAME_BYTES - overhead)
  h.processes[0].data?.(text)
  const snapshot = h.service.snapshot(7, terminal.terminalId)
  expect(snapshot.output).toBe(text)
  expect(await h.call('read', { terminalId: terminal.terminalId, after: snapshot.sequence })).toMatchObject({
    kind: 'output', sequence: snapshot.sequence, data: '', reset: false, lostOutput: false
  })
  expect(await h.call('read', { terminalId: terminal.terminalId, after: 0 })).toMatchObject({
    ...empty, data: text
  })
  h.processes[0].exit?.({ exitCode: 0 })
})

it('keeps slow and current consumers on their own sequence deltas', async () => {
  vi.useFakeTimers()
  const h = setup(), terminal = await h.open()
  h.processes[0].data?.('first')
  const first = h.service.snapshot(7, terminal.terminalId).sequence
  for (let i = 0; i < 129; i++) {
    h.processes[0].data?.('x')
    h.service.snapshot(7, terminal.terminalId)
  }
  expect(await h.call('read', { terminalId: terminal.terminalId, after: first })).toMatchObject({
    kind: 'output', reset: false, lostOutput: false, data: 'x'.repeat(129)
  })
  const latest = h.service.snapshot(7, terminal.terminalId).sequence
  h.processes[0].data?.('last')
  expect(await h.call('read', { terminalId: terminal.terminalId, after: latest })).toMatchObject({
    kind: 'output', reset: false, lostOutput: false, data: 'last'
  })
  h.processes[0].exit?.({ exitCode: 0 })
})

it('requires explicit write, rejects cross-owner, and preserves independent close/input lanes until real exit', async () => {
  const h = setup(), a = await h.open('a'), b = await h.open('b')
  h.processes[1].data?.('b'.repeat(AGENT_FRAME_BYTES))
  const first = await h.call('read', { terminalId: b.terminalId, after: 0 })
  if (first.kind !== 'output' || !first.cursor) throw new Error('expected cursor')
  await expect(h.call('write', { terminalId: a.terminalId, data: 'x' }, { ...h.context, ownerId: 8 })).rejects.toThrow(/owner/)
  expect(h.processes[0].write).not.toHaveBeenCalled()
  let closed = false
  const close = h.call('close', { terminalId: a.terminalId }).then(result => { closed = true; return result })
  expect(h.processes[0].kill).toHaveBeenCalledOnce()
  await expect(h.call('close', { terminalId: a.terminalId })).rejects.toThrow(/pending/)
  await h.call('write', { terminalId: b.terminalId, data: 'pwd\r' })
  expect(h.processes[1].write).toHaveBeenCalledWith('pwd\r')
  await Promise.resolve()
  expect(closed).toBe(false)
  const continuation = await h.call('read', { terminalId: b.terminalId, after: 0, cursor: first.cursor })
  expect(continuation).toMatchObject({ kind: 'output', sequence: first.sequence, reset: false, lostOutput: false })
  await expect(h.call('read', { terminalId: a.terminalId, after: 0 })).rejects.toThrow()
  h.processes[0].exit?.({ exitCode: 9 })
  expect(await close).toEqual({ kind: 'closed', terminalId: a.terminalId })
  h.processes[1].exit?.({ exitCode: 0 })
})

it('retires reads without taking service ownership and returns the actual close receipt', async () => {
  const h = setup(), terminal = await h.open()
  const shutdown = vi.spyOn(h.service, 'shutdown')
  const closing = h.call('close', { terminalId: terminal.terminalId })
  const completed = expect(closing).resolves.toEqual({ kind: 'closed', terminalId: terminal.terminalId })
  h.domain.retire?.()
  let drained = false
  const drain = h.domain.shutdown!().then(() => { drained = true })
  await Promise.resolve()
  expect(drained).toBe(false)
  expect(shutdown).not.toHaveBeenCalled()
  h.processes[0].exit?.({ exitCode: 0 })
  await completed; await drain
  expect(drained).toBe(true)
  await expect(h.call('snapshot')).rejects.toThrow(/retired/)
  // The composition service remains available to its separate owner port.
  expect(h.service.snapshots(7)).toEqual([])
})

it('blocks delayed canonical authorization after retirement before any spawn', async () => {
  const h = setup()
  let release!: () => void
  h.assertCwd.mockImplementationOnce(() => new Promise<void>(done => { release = done }))
  const opening = h.open()
  const rejected = expect(opening).rejects.toThrow(/retired/)
  // Wait only mock microtasks; no shell, real filesystem or timers.
  for (let i = 0; i < 8 && !release; i++) await Promise.resolve()
  expect(release).toBeTypeOf('function')
  h.domain.retire?.(); release()
  await rejected
  expect(mocks.spawn).not.toHaveBeenCalled()
})
