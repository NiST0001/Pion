import { beforeEach, expect, it, vi } from 'vitest'
import { AtomicJsonPrecommitError, settleJsonQueue, writeAtomicJson } from '../../../src/main/atomic-json-file'

const io = vi.hoisted(() => ({ mkdir: vi.fn(), open: vi.fn(), rename: vi.fn(), unlink: vi.fn(), link: vi.fn() }))
vi.mock('node:fs/promises', () => io)
const handle = { writeFile: vi.fn(), sync: vi.fn(), close: vi.fn() }

beforeEach(() => {
  vi.resetAllMocks()
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockResolvedValue(handle)
  io.rename.mockResolvedValue(undefined)
  io.link.mockResolvedValue(undefined)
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

it('settles rejected operations including a legacy closeUnknown tag', async () => {
  for (const closeUnknown of [undefined, false, 'true']) {
    const failure = Object.assign(new Error('ordinary failure'), { closeUnknown })
    await expect(settleJsonQueue(Promise.reject(failure))).resolves.toBeUndefined()
  }
  const failure = Object.assign(new Error('unknown close'), { closeUnknown: true, handle })
  const tail = settleJsonQueue(Promise.reject(failure))
  await expect(tail).resolves.toBeUndefined()
  const later = vi.fn()
  await tail.then(later)
  expect(later).toHaveBeenCalledTimes(1)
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

it.each(['operation', 'cleanup'] as const)('reports %s cleanup failure without poisoning later operations', async (stage) => {
  const failure = Object.assign(new Error('write failed'), { closeUnknown: stage === 'operation', handle })
  const cleanup = Object.assign(new Error('cleanup failed'), { closeUnknown: stage === 'cleanup' })
  handle.writeFile.mockRejectedValueOnce(failure)
  io.unlink.mockRejectedValueOnce(cleanup)
  const observed = writeAtomicJson('/project/settings.json', {})
  await expect(observed).rejects.toMatchObject({ errors: [failure, cleanup], cause: failure })
  await expect(settleJsonQueue(observed)).resolves.toBeUndefined()
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(io.rename).not.toHaveBeenCalled()
})

it('preserves no-replace publication success when private staging cleanup fails', async () => {
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {})
  const cleanup = new Error('cleanup failed')
  io.unlink.mockRejectedValueOnce(cleanup)
  await expect(writeAtomicJson('/project/settings.json', {}, undefined, true)).resolves.toBeUndefined()
  expect(io.link).toHaveBeenCalledTimes(1)
  expect(warn).toHaveBeenCalledWith('[oneiron] JSON published; staging cleanup failed:', cleanup)
  warn.mockRestore()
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
