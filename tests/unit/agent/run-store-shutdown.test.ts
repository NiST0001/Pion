import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { RunOperation } from '../../../src/shared/operations'

const fs = vi.hoisted(() => ({ open: vi.fn(), mkdir: vi.fn(), writeFile: vi.fn(), rename: vi.fn() }))
vi.mock('node:fs/promises', () => fs)

import { EMPTY_TOKEN_USAGE, RunStore } from '../../../src/main/run-store'

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}

function run(state: RunOperation['state'] = 'queued'): RunOperation {
  return {
    id: 'run-1', cwd: '/project', kind: 'prompt', state, createdAt: 1,
    prompt: { message: 'test', images: [] }, promptPreview: 'test',
    usage: { ...EMPTY_TOKEN_USAGE }, tools: [], compactions: [], revision: 0
  }
}

const missing = () => Object.assign(new Error('missing'), { code: 'ENOENT' })
const file = (runs: RunOperation[]) => JSON.stringify({ version: 1, runs })

beforeEach(() => {
  vi.clearAllMocks()
  fs.open.mockRejectedValue(missing())
  fs.mkdir.mockResolvedValue(undefined)
  fs.writeFile.mockResolvedValue(undefined)
  fs.rename.mockResolvedValue(undefined)
})

afterEach(() => { vi.useRealTimers() })

describe('RunStore shutdown', () => {
  it('waits for the actual read, close and recovery write while closing admission synchronously', async () => {
    const reading = deferred<string>()
    const closing = deferred<void>()
    const writing = deferred<void>()
    const writeStarted = deferred<void>()
    fs.open.mockResolvedValue({ readFile: () => reading.promise, close: () => closing.promise })
    fs.writeFile.mockImplementation(() => { writeStarted.resolve(); return writing.promise })
    const store = new RunStore('/profile/runs.json')
    const load = store.load()
    expect(store.load()).toBe(load)
    const shutdown = store.shutdown()
    expect(store.shutdown()).toBe(shutdown)
    expect(() => store.create(run())).toThrow()
    await expect(store.load()).rejects.toThrow()
    let done = false
    void shutdown.then(() => { done = true })
    reading.resolve(file([run('running')]))
    await Promise.resolve()
    expect(done).toBe(false)
    expect(fs.writeFile).not.toHaveBeenCalled()
    closing.resolve()
    await writeStarted.promise
    expect(done).toBe(false)
    expect(JSON.parse(fs.writeFile.mock.calls[0][1]).runs[0].state).toBe('interrupted')
    writing.resolve()
    await Promise.all([load, shutdown])
    expect(fs.rename).toHaveBeenCalledTimes(1)
    expect(done).toBe(true)
    expect(() => store.update('run-1', () => {})).toThrow()
  })

  it('drains an in-flight write before the final snapshot and retires the debounce timer', async () => {
    vi.useFakeTimers()
    const firstWrite = deferred<void>()
    const firstStarted = deferred<void>()
    const secondWrite = deferred<void>()
    const secondStarted = deferred<void>()
    fs.writeFile.mockImplementationOnce(() => { firstStarted.resolve(); return firstWrite.promise })
      .mockImplementationOnce(() => { secondStarted.resolve(); return secondWrite.promise })
    const store = new RunStore('/profile/runs.json')
    await store.load()
    store.create(run())
    const flush = store.flush()
    await firstStarted.promise
    store.update('run-1', (item) => { item.state = 'completed' })
    expect(vi.getTimerCount()).toBe(1)
    const shutdown = store.shutdown()
    expect(vi.getTimerCount()).toBe(0)
    expect(() => store.recordUsageEntry({ cwd: '/project' }, {})).toThrow()
    await expect(store.flush()).rejects.toThrow()
    expect(fs.writeFile).toHaveBeenCalledTimes(1)
    firstWrite.resolve()
    await flush
    await secondStarted.promise
    expect(JSON.parse(fs.writeFile.mock.calls[1][1]).runs[0].state).toBe('completed')
    let done = false
    void shutdown.then(() => { done = true })
    await Promise.resolve()
    expect(done).toBe(false)
    secondWrite.resolve()
    await shutdown
    expect(fs.rename).toHaveBeenCalledTimes(2)
    expect(vi.getTimerCount()).toBe(0)
  })

  it.each(['read', 'close', 'malformed'] as const)('preserves the source on %s failure', async (failure) => {
    const error = failure === 'close' ? missing() : new Error(`${failure} failed`)
    fs.open.mockResolvedValue({
      readFile: () => failure === 'read' ? Promise.reject(error) : Promise.resolve(failure === 'malformed' ? '{' : file([])),
      close: () => failure === 'close' ? Promise.reject(error) : Promise.resolve()
    })
    const store = new RunStore('/profile/runs.json')
    await expect(store.load()).rejects.toThrow()
    expect(() => store.create(run())).toThrow()
    const shutdown = store.shutdown()
    expect(store.shutdown()).toBe(shutdown)
    await expect(shutdown).resolves.toBeUndefined()
    expect(fs.writeFile).not.toHaveBeenCalled()
    expect(fs.rename).not.toHaveBeenCalled()
  })

  it('waits for a write started by the timer', async () => {
    vi.useFakeTimers()
    const writing = deferred<void>()
    const started = deferred<void>()
    fs.writeFile.mockImplementation(() => { started.resolve(); return writing.promise })
    const store = new RunStore('/profile/runs.json')
    await store.load()
    store.create(run())
    vi.advanceTimersByTime(300)
    await started.promise
    const shutdown = store.shutdown()
    let done = false
    void shutdown.then(() => { done = true })
    await Promise.resolve()
    expect(done).toBe(false)
    writing.resolve()
    await shutdown
    expect(fs.writeFile).toHaveBeenCalledTimes(1)
    expect(fs.rename).toHaveBeenCalledTimes(1)
  })

  it('reports a failed final snapshot after draining an earlier failed write', async () => {
    const writing = deferred<void>()
    const started = deferred<void>()
    fs.writeFile.mockImplementation(() => { started.resolve(); return writing.promise })
    const store = new RunStore('/profile/runs.json')
    await store.load()
    store.create(run())
    const flush = store.flush()
    await started.promise
    store.update('run-1', (item) => { item.state = 'completed' })
    const shutdown = store.shutdown()
    const error = new Error('write failed')
    writing.reject(error)
    await expect(flush).rejects.toBe(error)
    await expect(shutdown).rejects.toBe(error)
    await expect(store.shutdown()).rejects.toBe(error)
    expect(fs.writeFile).toHaveBeenCalledTimes(2)
    expect(JSON.parse(fs.writeFile.mock.calls[1][1]).runs[0].state).toBe('completed')
    expect(fs.rename).not.toHaveBeenCalled()
    expect(store.get('run-1')?.state).toBe('completed')
  })

  it.each(['write', 'rename'] as const)('allows an explicit retry after an ordinary %s failure', async (failure) => {
    const error = new Error(`${failure} failed`)
    if (failure === 'write') fs.writeFile.mockRejectedValueOnce(error)
    else fs.rename.mockRejectedValueOnce(error)
    const store = new RunStore('/profile/runs.json')
    await store.load()
    store.create(run())
    await expect(store.flush()).rejects.toBe(error)
    expect(fs.writeFile).toHaveBeenCalledTimes(1)
    expect(fs.rename).toHaveBeenCalledTimes(failure === 'write' ? 0 : 1)
    store.update('run-1', item => { item.state = 'completed' })
    await store.flush()
    expect(fs.writeFile).toHaveBeenCalledTimes(2)
    expect(JSON.parse(fs.writeFile.mock.calls[1][1]).runs[0].state).toBe('completed')
    expect(fs.rename).toHaveBeenLastCalledWith(fs.writeFile.mock.calls[1][0], store.filePath)
    await store.shutdown()
    expect(fs.writeFile).toHaveBeenCalledTimes(2)
  })

  it('discards a reentrant update when its producer closes the store', async () => {
    const store = new RunStore('/profile/runs.json')
    await store.load()
    store.create(run())
    expect(() => store.update('run-1', (item) => {
      void store.shutdown()
      item.state = 'completed'
    })).toThrow()
    await store.shutdown()
    expect(store.get('run-1')?.state).toBe('queued')
  })
})
