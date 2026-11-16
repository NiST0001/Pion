import { beforeEach, expect, it, vi } from 'vitest'
import { AtomicJsonPrecommitError, settleJsonQueue, writeAtomicJson } from '../../../src/main/atomic-json-file'

const io = vi.hoisted(() => ({ mkdir: vi.fn(), open: vi.fn(), rename: vi.fn(), unlink: vi.fn() }))
vi.mock('node:fs/promises', () => io)
const handle = { writeFile: vi.fn(), sync: vi.fn(), close: vi.fn() }

beforeEach(() => {
  vi.resetAllMocks()
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockResolvedValue(handle)
  io.rename.mockResolvedValue(undefined)
  io.unlink.mockResolvedValue(undefined)
  handle.writeFile.mockResolvedValue(undefined)
  handle.sync.mockResolvedValue(undefined)
  handle.close.mockResolvedValue(undefined)
})

it('cleans its closed wx staging file when the publication owner retires', async () => {
  const failure = new Error('retired owner')
  const observed = writeAtomicJson('/project/settings.json', { enabled: true }, () => { throw failure })
  await expect(observed).rejects.toBeInstanceOf(AtomicJsonPrecommitError)
  await expect(observed).rejects.toMatchObject({ cause: failure })
  const temporary = io.open.mock.calls[0][0]
  expect(io.open).toHaveBeenCalledWith(temporary, 'wx', 0o600)
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(io.rename).not.toHaveBeenCalled()
  expect(io.unlink).toHaveBeenCalledExactlyOnceWith(temporary)
})

it('settles ordinary failures but retains the original explicit resource uncertainty', async () => {
  for (const closeUnknown of [undefined, false, 'true']) {
    const failure = Object.assign(new Error('ordinary failure'), { closeUnknown })
    await expect(settleJsonQueue(Promise.reject(failure))).resolves.toBeUndefined()
  }
  const failure = Object.assign(new Error('unknown close'), { closeUnknown: true, handle })
  const tail = settleJsonQueue(Promise.reject(failure))
  // Delay the caller observation: the helper must observe its rejected private tail internally.
  await new Promise<void>((resolve) => setImmediate(resolve))
  await expect(tail).rejects.toBe(failure)
  const later = vi.fn()
  await expect(tail.then(later)).rejects.toBe(failure)
  expect(later).not.toHaveBeenCalled()
  expect(failure.handle).toBe(handle)
})

it('keeps queue settlement pending until the actual operation finishes', async () => {
  let finish!: () => void
  const operation = new Promise<void>((resolve) => { finish = resolve })
  let done = false
  const tail = settleJsonQueue(operation)
  void tail.then(() => { done = true })
  await Promise.resolve()
  expect(done).toBe(false)
  finish()
  await tail
  expect(done).toBe(true)
})

it.each(['operation', 'cleanup'] as const)('preserves explicit %s uncertainty through cleanup aggregation', async (stage) => {
  const failure = Object.assign(new Error('write failed'), { closeUnknown: stage === 'operation', handle })
  const cleanup = Object.assign(new Error('cleanup failed'), { closeUnknown: stage === 'cleanup' })
  handle.writeFile.mockRejectedValueOnce(failure)
  io.unlink.mockRejectedValueOnce(cleanup)
  const observed = writeAtomicJson('/project/settings.json', {})
  await expect(observed).rejects.toMatchObject({ errors: [failure, cleanup], cause: failure, closeUnknown: true })
  await expect(settleJsonQueue(observed)).rejects.toBe(await observed.catch((error: unknown) => error))
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(io.rename).not.toHaveBeenCalled()
})

it('never cleans a staging path whose exclusive open failed', async () => {
  const failure = Object.assign(new Error('occupied staging path'), { code: 'EEXIST' })
  io.open.mockRejectedValueOnce(failure)
  await expect(writeAtomicJson('/project/settings.json', {})).rejects.toBe(failure)
  expect(handle.close).not.toHaveBeenCalled()
  expect(io.unlink).not.toHaveBeenCalled()
  expect(io.rename).not.toHaveBeenCalled()
})

it('waits for actual close before checking the owner and publishing', async () => {
  let finish!: () => void
  let entered!: () => void
  const closing = new Promise<void>((resolve) => { finish = resolve })
  const started = new Promise<void>((resolve) => { entered = resolve })
  handle.close.mockImplementationOnce(() => { entered(); return closing })
  const guard = vi.fn()
  const pending = writeAtomicJson('/project/settings.json', {}, guard)
  await started
  expect(guard).not.toHaveBeenCalled()
  expect(io.rename).not.toHaveBeenCalled()
  finish()
  await pending
  expect(guard).toHaveBeenCalledTimes(1)
  expect(io.rename).toHaveBeenCalledExactlyOnceWith(io.open.mock.calls[0][0], '/project/settings.json')
})

it('retains an uncertain-close staging file without retrying close or publishing', async () => {
  const failure = Object.assign(new Error('close outcome unknown'), { closeUnknown: true })
  handle.close.mockRejectedValueOnce(failure)
  const guard = vi.fn()
  await expect(writeAtomicJson('/project/settings.json', {}, guard)).rejects.toBe(failure)
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(guard).not.toHaveBeenCalled()
  expect(io.unlink).not.toHaveBeenCalled()
  expect(io.rename).not.toHaveBeenCalled()
})
