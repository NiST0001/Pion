import { afterEach, expect, it, vi } from 'vitest'
import { resolve } from 'node:path'
import { realpath } from 'node:fs/promises'
import { TerminalService } from '../../../src/main/terminal-service'

const mocks = vi.hoisted(() => ({ spawn: vi.fn() }))
vi.mock('node-pty', () => ({ spawn: mocks.spawn }))
vi.mock('node:fs/promises', () => ({
  realpath: vi.fn(async (path: string) => path), stat: vi.fn(async () => ({ isDirectory: () => true }))
}))
afterEach(() => { vi.useRealTimers(); vi.clearAllMocks() })
function setup(loadPty?: () => Promise<typeof import('node-pty')>) {
  const processes: Array<{ exit?: (event: { exitCode: number }) => void; data?: (text: string) => void; kill: ReturnType<typeof vi.fn> }> = []
  mocks.spawn.mockImplementation(() => {
    const p: typeof processes[number] = { kill: vi.fn() }
    processes.push(p)
    return { kill: p.kill, write: vi.fn(), resize: vi.fn(),
      onData(fn: (text: string) => void) { p.data = fn; return { dispose() { p.data = undefined } } },
      onExit(fn: (e: { exitCode: number }) => void) { p.exit = fn; return { dispose() { p.exit = undefined } } } }
  })
  const service = new TerminalService(loadPty), send = vi.fn()
  service.bindOwner(1, { isDestroyed: () => false, send })
  const open = (i: number) => service.open(1, resolve('/', `native-${i}`), 80, 24)
  return { service, send, processes, open }
}

it('uses the injected loader lazily and preserves unavailable errors without a default import fallback', async () => {
  const loadPty = vi.fn(async (): Promise<typeof import('node-pty')> => { throw new Error('private ABI unavailable') })
  const h = setup(loadPty)
  expect(h.service.snapshots(1)).toEqual([])
  expect(() => h.service.readSince(1, 'missing', 0)).toThrow()
  expect(loadPty).not.toHaveBeenCalled()
  await expect(h.open(0)).rejects.toThrow('private ABI unavailable')
  expect(loadPty).toHaveBeenCalledOnce()
  expect(mocks.spawn).not.toHaveBeenCalled()
  await h.service.shutdown()
})

it('retains all contiguous flush deltas without segment or character loss', async () => {
  vi.useFakeTimers()
  const h = setup(), terminal = await h.open(0)
  expect(h.service.readSince(1, terminal.id, 0)).toMatchObject({ sequence: 0, data: '', reset: true, lostOutput: false })
  h.processes[0].data?.('initial')
  const initial = h.service.readSince(1, terminal.id, 0)
  expect(initial).toMatchObject({ sequence: 1, data: 'initial', reset: true, lostOutput: false })
  h.processes[0].data?.('\u001b[31mnext')
  const delta = h.service.readSince(1, terminal.id, initial.sequence)
  expect(delta).toMatchObject({ sequence: 2, data: '\u001b[31mnext', reset: false, lostOutput: false })
  expect(h.service.readSince(1, terminal.id, delta.sequence)).toMatchObject({ sequence: 2, data: '', reset: false, lostOutput: false })
  for (let i = 0; i < 129; i++) {
    h.processes[0].data?.('x')
    h.service.snapshot(1, terminal.id)
  }
  expect(h.service.readSince(1, terminal.id, delta.sequence)).toMatchObject({ data: 'x'.repeat(129), reset: false, lostOutput: false })
  // Large updates retain their original sequence and complete bytes.
  const before = h.service.snapshot(1, terminal.id).sequence
  h.processes[0].data?.('a'.repeat(150000)); h.service.snapshot(1, terminal.id)
  h.processes[0].data?.('b'.repeat(150000)); h.service.snapshot(1, terminal.id)
  expect(h.service.readSince(1, terminal.id, before)).toMatchObject({ data: 'a'.repeat(150000) + 'b'.repeat(150000), reset: false, lostOutput: false })
  const latest = h.service.snapshot(1, terminal.id).sequence
  expect(h.service.readSince(1, terminal.id, latest - 1)).toMatchObject({ data: 'b'.repeat(150000), reset: false, lostOutput: false })
  expect(h.service.readSince(1, terminal.id, 0)).toMatchObject({ reset: true, lostOutput: false })
  // A single large pending flush is still one complete real update.
  h.processes[0].data?.('c'.repeat(400000))
  expect(h.service.readSince(1, terminal.id, latest)).toMatchObject({ data: 'c'.repeat(400000), reset: false, lostOutput: false })
  const truncated = h.service.snapshot(1, terminal.id).sequence
  h.processes[0].data?.('recovered')
  expect(h.service.readSince(1, terminal.id, truncated)).toMatchObject({ data: 'recovered', reset: false, lostOutput: false })
  h.processes[0].exit?.({ exitCode: 3 })
  expect(h.service.readSince(1, terminal.id, truncated + 1)).toMatchObject({ sequence: truncated + 2, data: '', reset: false, lostOutput: false, exitCode: 3 })
})

it('allows explicit terminals beyond eight while joining exit and caching eight exited snapshots', async () => {
  const h = setup()
  const live = []
  for (let i = 0; i < 8; i++) live.push(await h.open(i))
  let closed = false
  const closing = h.service.closeAndWait(1, live[0].id).then(() => { closed = true })
  await expect(h.open(8)).resolves.toMatchObject({ cwd: resolve('/native-8') })
  await Promise.resolve()
  expect(closed).toBe(false)
  h.processes[0].exit?.({ exitCode: 0 }); await closing
  for (const p of h.processes.slice(1)) p.exit?.({ exitCode: 0 })
  const oldest = h.service.snapshots(1)[0]
  h.service.snapshot(1, oldest.id) // Refresh replay LRU.
  await h.open(9); h.processes[9].exit?.({ exitCode: 0 })
  expect(h.service.snapshots(1)).toHaveLength(8)
  expect(h.service.snapshots(1).some(s => s.id === oldest.id)).toBe(true)
  expect(() => h.service.assertWorktreeDeletionIdle(resolve('/native-0'))).not.toThrow()
})

it('isolates a throwing private sink and never treats kill failure as exit evidence', async () => {
  vi.useFakeTimers()
  const h = setup(), terminal = await h.open(0)
  h.send.mockImplementation(() => { throw new Error('sink closed') })
  h.processes[0].data?.('private-output')
  expect(h.service.snapshot(1, terminal.id).output).toBe('private-output')
  h.processes[0].kill.mockImplementation(() => { throw new Error('unknown') })
  let done = false
  const closing = h.service.closeAndWait(1, terminal.id).then(() => { done = true })
  const shutdown = h.service.shutdown()
  await Promise.resolve()
  expect(done).toBe(false)
  expect(() => h.service.assertWorktreeDeletionIdle(terminal.cwd)).toThrow()
  h.processes[0].exit?.({ exitCode: 0 })
  await closing; await shutdown
  expect(done).toBe(true)
})

it('joins delayed open preparation and rejects owner rebinding until its real disposal drains', async () => {
  const h = setup()
  let release!: (cwd: string) => void
  vi.mocked(realpath).mockImplementationOnce(() => new Promise<string>(done => { release = done }))
  const opening = h.open(0)
  const rejected = expect(opening).rejects.toThrow(/窗口已关闭/)
  let drained = false
  const disposal = h.service.disposeOwner(1).then(() => { drained = true })
  expect(() => h.service.bindOwner(1, { isDestroyed: () => false, send: vi.fn() })).toThrow()
  await Promise.resolve()
  expect(drained).toBe(false)
  release(resolve('/native-0'))
  await rejected; await disposal
  expect(mocks.spawn).not.toHaveBeenCalled()
  h.service.bindOwner(2, { isDestroyed: () => false, send: vi.fn() })
  expect(h.service.snapshots(2)).toEqual([])
})
