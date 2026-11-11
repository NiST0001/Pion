import { afterEach, expect, it, vi } from 'vitest'
const io = vi.hoisted(() => ({ open: vi.fn(), mkdir: vi.fn(), writeFile: vi.fn(), rename: vi.fn(), unlink: vi.fn() }))
vi.mock('node:fs/promises', () => io)
import { QuestionSettingsStore } from '../../src/main/question-settings'
import { readRuntimeQuestionSettings } from '../../src/main/agent/ask-user'

afterEach(() => { vi.useRealTimers(); vi.unstubAllEnvs(); vi.resetAllMocks() })
function writeHandle() {
  return { writeFile: io.writeFile, close: vi.fn().mockResolvedValue(undefined) }
}
function file(timeoutMinutes: number | null = 10) {
  let read = false
  return {
    read: vi.fn(async (buffer: Buffer) => {
      if (read) return { bytesRead: 0 }
      read = true
      const value = Buffer.from(JSON.stringify({ timeoutMinutes }))
      value.copy(buffer)
      return { bytesRead: value.length }
    }),
    close: vi.fn().mockResolvedValue(undefined)
  }
}

it('propagates path provider ENOENT without treating it as a missing file or accessing disk', async () => {
  const failure = Object.assign(new Error('profile unavailable'), { code: 'ENOENT' })
  const store = new QuestionSettingsStore(() => { throw failure })
  await expect(store.get()).rejects.toBe(failure)
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toBe(failure)
  expect(io.open).not.toHaveBeenCalled()
  expect(io.mkdir).not.toHaveBeenCalled()
  expect(io.writeFile).not.toHaveBeenCalled()
  expect(io.rename).not.toHaveBeenCalled()
  expect(io.unlink).not.toHaveBeenCalled()
})

it('requires the live question owner in managed runtime mode without reading an old file', async () => {
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/isolated/old-questions.json')
  await expect(readRuntimeQuestionSettings()).rejects.toThrow('所属 owner 端口尚未接线')
  expect(io.open).not.toHaveBeenCalled()
})

it('uses defaults only when the requested settings file is missing', async () => {
  io.open.mockRejectedValue(Object.assign(new Error('missing file'), { code: 'ENOENT' }))
  const store = new QuestionSettingsStore(() => '/isolated/pion-questions.json')
  await expect(store.get()).resolves.toEqual({ timeoutMinutes: 10 })
  expect(io.open).toHaveBeenCalledWith('/isolated/pion-questions.json', 'r')
})

it.each(['read', 'close'] as const)('propagates %s ENOENT after a successful open', async (stage) => {
  const failure = Object.assign(new Error(`${stage} failed`), { code: 'ENOENT' })
  const handle = file()
  handle[stage].mockRejectedValue(failure)
  io.open.mockResolvedValue(handle)
  const store = new QuestionSettingsStore(() => '/isolated/pion-questions.json')
  await expect(store.get()).rejects.toBe(failure)
  expect(handle.close).toHaveBeenCalledTimes(1)
})

it.each(['read', 'close'] as const)('runtime rejects %s ENOENT after a successful open', async (stage) => {
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/isolated/pion-questions.json')
  const failure = Object.assign(new Error(`${stage} failed`), { code: 'ENOENT' })
  const handle = file()
  handle[stage].mockRejectedValue(failure)
  io.open.mockResolvedValue(handle)
  await expect(readRuntimeQuestionSettings()).rejects.toThrow('无法读取 AI 提问设置')
  expect(handle.close).toHaveBeenCalledTimes(1)
})

it('requires an explicit path provider without a host fallback', async () => {
  // @ts-expect-error the store requires an explicit path provider
  const store = new QuestionSettingsStore()
  await expect(store.get()).rejects.toThrow()
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow()
  expect(io.open).not.toHaveBeenCalled()
  expect(io.mkdir).not.toHaveBeenCalled()
})

it('refreshes a read that settles after a newer save without releasing its actual slot early', async () => {
  let finish!: (value: ReturnType<typeof file>) => void
  let reads = 0
  io.open.mockImplementation((_path, flags) => flags === 'wx'
    ? Promise.resolve(writeHandle())
    : ++reads === 1 ? new Promise((done) => { finish = done }) : Promise.resolve(file(20)))
  io.mkdir.mockResolvedValue(undefined)
  io.unlink.mockResolvedValue(undefined)
  io.writeFile.mockResolvedValue(undefined)
  io.rename.mockResolvedValue(undefined)
  const store = new QuestionSettingsStore(() => '/settings')
  const oldRead = store.get()
  await expect(store.set({ timeoutMinutes: 20 })).resolves.toEqual({ timeoutMinutes: 20 })
  const afterSave = store.get()
  const closing = store.shutdown()
  expect(store.shutdown()).toBe(closing)
  await expect(store.get()).rejects.toThrow('关闭')
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow('关闭')
  expect(reads).toBe(1)
  finish(file(10))
  await expect(oldRead).resolves.toEqual({ timeoutMinutes: 20 })
  await expect(afterSave).resolves.toEqual({ timeoutMinutes: 20 })
  await expect(closing).resolves.toBeUndefined()
  expect(reads).toBe(2)
})

it('rejects late reads even if the timeout callback has not run', async () => {
  const clock = vi.spyOn(performance, 'now').mockReturnValue(0)
  let finish!: (value: ReturnType<typeof file>) => void
  io.open.mockImplementation(() => new Promise((done) => { finish = done }))
  const store = new QuestionSettingsStore(() => '/settings')
  const reading = store.get()
  clock.mockReturnValue(5001)
  finish(file())
  await expect(reading).rejects.toThrow('超时')
})

it('checks the deadline between save stages without waiting for a timer callback', async () => {
  const clock = vi.spyOn(performance, 'now').mockReturnValue(0)
  io.mkdir.mockImplementation(async () => { clock.mockReturnValue(5001) })
  io.unlink.mockResolvedValue(undefined)
  const store = new QuestionSettingsStore(() => '/settings')
  await expect(store.set({ timeoutMinutes: 20 })).rejects.toThrow('超时')
  expect(io.writeFile).not.toHaveBeenCalled()
  expect(io.rename).not.toHaveBeenCalled()
})

it('reports an already committed rename that finishes after the deadline', async () => {
  const clock = vi.spyOn(performance, 'now').mockReturnValue(0)
  let finish!: () => void
  let entered!: () => void
  const started = new Promise<void>((resolve) => { entered = resolve })
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockResolvedValue(writeHandle())
  io.writeFile.mockResolvedValue(undefined)
  io.unlink.mockResolvedValue(undefined)
  io.rename.mockImplementation(() => { entered(); return new Promise<void>((resolve) => { finish = resolve }) })
  const store = new QuestionSettingsStore(() => '/settings')
  const saving = store.set({ timeoutMinutes: 20 })
  await started
  clock.mockReturnValue(5001)
  finish()
  await expect(saving).rejects.toThrow('已保存但等待超时')
  expect(io.rename).toHaveBeenCalledTimes(1)
})

it('main read deadline retains one actual operation until late open/read/close settle', async () => {
  vi.useFakeTimers()
  let finish!: (value: ReturnType<typeof file>) => void
  io.open.mockImplementation(() => new Promise((done) => { finish = done }))
  const store = new QuestionSettingsStore(() => '/settings')
  const first = store.get()
  const rejected = expect(first).rejects.toThrow('超时')
  await vi.advanceTimersByTimeAsync(5000)
  await rejected
  const second = store.get()
  expect(io.open).toHaveBeenCalledTimes(1)
  const handle = file()
  finish(handle)
  expect(await second).toEqual({ timeoutMinutes: 10 })
  expect(handle.close).toHaveBeenCalledTimes(1)
})

it('runtime read deadline preserves its process-wide slot until the actual late operation settles', async () => {
  vi.useFakeTimers()
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/settings')
  let finish!: (value: ReturnType<typeof file>) => void
  io.open.mockImplementation(() => new Promise((done) => { finish = done }))
  const rejected = expect(readRuntimeQuestionSettings()).rejects.toThrow('超时')
  await vi.advanceTimersByTimeAsync(5000)
  await rejected
  await expect(readRuntimeQuestionSettings()).rejects.toThrow('仍在读取')
  expect(io.open).toHaveBeenCalledTimes(1)
  const handle = file()
  finish(handle)
  await vi.advanceTimersByTimeAsync(0)
  expect(handle.close).toHaveBeenCalledTimes(1)
  io.open.mockResolvedValue(file())
  expect(await readRuntimeQuestionSettings()).toEqual({ timeoutMinutes: 10 })
})

it('expired main save does not publish a late temporary write or release its slot prematurely', async () => {
  vi.useFakeTimers()
  let finish!: () => void
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockImplementation(() => Promise.resolve(writeHandle()))
  io.unlink.mockResolvedValue(undefined)
  io.writeFile.mockImplementation(() => new Promise<void>((done) => { finish = done }))
  const store = new QuestionSettingsStore(() => '/settings')
  const rejected = expect(store.set({ timeoutMinutes: null })).rejects.toThrow('超时')
  await vi.advanceTimersByTimeAsync(5000)
  await rejected
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow('仍在保存')
  finish()
  await vi.advanceTimersByTimeAsync(0)
  expect(io.rename).not.toHaveBeenCalled()
  expect(io.unlink).toHaveBeenCalledTimes(1)
  io.writeFile.mockResolvedValue(undefined)
  io.rename.mockResolvedValue(undefined)
  expect(await store.set({ timeoutMinutes: 10 })).toEqual({ timeoutMinutes: 10 })
})

it.each(['read', 'write'] as const)('shutdown waits for a timed-out %s close and rejects new admission', async (kind) => {
  vi.useFakeTimers()
  let finish!: () => void
  const handle = kind === 'read' ? file() : writeHandle()
  handle.close.mockImplementation(() => new Promise<void>((resolve) => { finish = resolve }))
  io.open.mockResolvedValue(handle)
  io.mkdir.mockResolvedValue(undefined)
  io.writeFile.mockResolvedValue(undefined)
  io.unlink.mockResolvedValue(undefined)
  const store = new QuestionSettingsStore(() => '/settings')
  const request = kind === 'read' ? store.get() : store.set({ timeoutMinutes: 20 })
  const rejected = expect(request).rejects.toThrow('超时')
  await vi.advanceTimersByTimeAsync(5000)
  await rejected
  expect(handle.close).toHaveBeenCalledTimes(1)
  const shutdown = store.shutdown()
  const settled = vi.fn()
  void shutdown.then(settled, settled)
  await vi.advanceTimersByTimeAsync(0)
  expect(settled).not.toHaveBeenCalled()
  await expect(store.get()).rejects.toThrow('关闭')
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow('关闭')
  finish()
  await expect(shutdown).resolves.toBeUndefined()
  if (kind === 'write') {
    expect(io.open).toHaveBeenCalledWith(expect.stringMatching(/^\/settings\..+\.tmp$/), 'wx', 0o600)
    expect(io.rename).not.toHaveBeenCalled()
    expect(io.unlink).toHaveBeenCalledTimes(1)
  }
})

it.each(['read close', 'write close', 'cleanup'] as const)('keeps %s failure sticky through shutdown', async (stage) => {
  const failure = new Error(stage)
  const handle = stage === 'read close' ? file() : writeHandle()
  if (stage !== 'cleanup') handle.close.mockRejectedValue(failure)
  io.open.mockResolvedValue(handle)
  io.mkdir.mockResolvedValue(undefined)
  io.writeFile.mockImplementation(stage === 'cleanup' ? async () => { throw new Error('write failed') } : async () => undefined)
  io.unlink.mockImplementation(stage === 'cleanup' ? async () => { throw failure } : async () => undefined)
  const store = new QuestionSettingsStore(() => '/settings')
  const request = stage === 'read close' ? store.get() : store.set({ timeoutMinutes: 20 })
  const observed = await request.catch((error: unknown) => error)
  if (stage === 'read close') expect(observed).toBe(failure)
  else {
    expect(observed).toBeInstanceOf(AggregateError)
    expect((observed as AggregateError).errors).toContain(failure)
    expect((observed as Error).message).toContain('恢复路径：/settings.')
  }
  await expect(store.get()).rejects.toBe(observed)
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toBe(observed)
  await expect(store.shutdown()).rejects.toBe(observed)
  if (stage === 'write close') expect(io.unlink).not.toHaveBeenCalled()
})

it('waits for late cleanup and reports its failure after save timeout', async () => {
  vi.useFakeTimers()
  let finish!: (error: Error) => void
  const failure = new Error('cleanup unknown')
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockResolvedValue(writeHandle())
  io.writeFile.mockRejectedValue(new Error('write failed'))
  io.unlink.mockImplementation(() => new Promise<void>((_resolve, reject) => { finish = reject }))
  const store = new QuestionSettingsStore(() => '/settings')
  const rejected = expect(store.set({ timeoutMinutes: 20 })).rejects.toThrow('超时')
  await vi.advanceTimersByTimeAsync(5000)
  await rejected
  const closing = store.shutdown()
  const observed = expect(closing).rejects.toMatchObject({ errors: [expect.any(Error), failure] })
  const settled = vi.fn()
  void closing.then(settled, settled)
  await vi.advanceTimersByTimeAsync(0)
  expect(settled).not.toHaveBeenCalled()
  finish(failure)
  await observed
})

it('checks the captured owner after the temporary handle closes and before rename', async () => {
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockResolvedValue(writeHandle())
  io.writeFile.mockResolvedValue(undefined)
  io.unlink.mockResolvedValue(undefined)
  const store = new QuestionSettingsStore(() => '/settings')
  let checks = 0
  await expect(store.set({ timeoutMinutes: 20 }, () => {
    if (++checks === 4) throw new Error('owner changed')
  })).rejects.toThrow('owner changed')
  expect(io.rename).not.toHaveBeenCalled()
  expect(io.unlink).toHaveBeenCalledTimes(1)
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it('registers a read before a path provider can synchronously start shutdown', async () => {
  let finish!: (handle: ReturnType<typeof file>) => void
  let closing!: Promise<void>
  const settled = vi.fn()
  io.open.mockImplementation(() => new Promise((resolve) => { finish = resolve }))
  const store = new QuestionSettingsStore(() => {
    closing = store.shutdown()
    void closing.then(settled, settled)
    return '/settings'
  })
  const reading = store.get()
  await Promise.resolve()
  await Promise.resolve()
  expect(settled).not.toHaveBeenCalled()
  await expect(store.get()).rejects.toThrow('关闭')
  finish(file())
  await expect(reading).resolves.toEqual({ timeoutMinutes: 10 })
  await expect(closing).resolves.toBeUndefined()
})

it.each(['path', 'owner', 'value'] as const)('registers a save before synchronous %s callback shutdown', async (source) => {
  let finish!: () => void
  let closing!: Promise<void>
  const settled = vi.fn()
  const close = () => { closing = store.shutdown(); void closing.then(settled, settled) }
  io.mkdir.mockImplementation(() => new Promise<void>((resolve) => { finish = resolve }))
  io.open.mockResolvedValue(writeHandle())
  io.writeFile.mockResolvedValue(undefined)
  io.rename.mockResolvedValue(undefined)
  const store = new QuestionSettingsStore(() => { if (source === 'path') close(); return '/settings' })
  const value = { get timeoutMinutes() { if (source === 'value') close(); return 20 } }
  const saving = store.set(value, () => { if (source === 'owner' && !closing) close() })
  await Promise.resolve()
  await Promise.resolve()
  expect(settled).not.toHaveBeenCalled()
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow('关闭')
  finish()
  await expect(saving).resolves.toEqual({ timeoutMinutes: 20 })
  await expect(closing).resolves.toBeUndefined()
})

it('quarantines an uncertain rename and preserves the temporary recovery path', async () => {
  const failure = new Error('rename uncertain')
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockResolvedValue(writeHandle())
  io.writeFile.mockResolvedValue(undefined)
  io.rename.mockRejectedValue(failure)
  const store = new QuestionSettingsStore(() => '/settings')
  const observed = await store.set({ timeoutMinutes: 20 }).catch((error: unknown) => error) as Error
  expect(observed.cause).toBe(failure)
  expect(observed.message).toContain(`恢复路径：${io.rename.mock.calls[0][0]}`)
  expect(io.unlink).not.toHaveBeenCalled()
  await expect(store.get()).rejects.toBe(observed)
  await expect(store.shutdown()).rejects.toBe(observed)
})

it('records a committed revision before rejecting a concurrent unknown read close', async () => {
  let finishRename!: () => void
  let enteredRename!: () => void
  const renameStarted = new Promise<void>((resolve) => { enteredRename = resolve })
  const failure = new Error('read close unknown')
  const readHandle = file()
  readHandle.close.mockRejectedValue(failure)
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockImplementation((_path, flags) => Promise.resolve(flags === 'wx' ? writeHandle() : readHandle))
  io.writeFile.mockResolvedValue(undefined)
  io.rename.mockImplementation(() => { enteredRename(); return new Promise<void>((resolve) => { finishRename = resolve }) })
  const store = new QuestionSettingsStore(() => '/settings')
  const before = (store as unknown as { revision: object }).revision
  const saving = store.set({ timeoutMinutes: 20 })
  await renameStarted
  await expect(store.get()).rejects.toBe(failure)
  finishRename()
  await expect(saving).rejects.toBe(failure)
  expect((store as unknown as { revision: object }).revision).not.toBe(before)
  expect(io.unlink).not.toHaveBeenCalled()
  await expect(store.shutdown()).rejects.toBe(failure)
})

it('preserves both primary and unknown close errors without unlinking the recovery file', async () => {
  const writeFailure = new Error('write failed')
  const closeFailure = new Error('close unknown')
  const handle = writeHandle()
  handle.close.mockRejectedValue(closeFailure)
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockResolvedValue(handle)
  io.writeFile.mockRejectedValue(writeFailure)
  const store = new QuestionSettingsStore(() => '/settings')
  const observed = await store.set({ timeoutMinutes: 20 }).catch((error: unknown) => error) as AggregateError
  expect(observed.errors).toEqual([writeFailure, closeFailure])
  expect(observed.message).toContain('恢复路径：/settings.')
  expect(io.unlink).not.toHaveBeenCalled()
  await expect(store.shutdown()).rejects.toBe(observed)
})

it('leaves a colliding temporary path untouched when exclusive open fails', async () => {
  const collision = Object.assign(new Error('collision'), { code: 'EEXIST' })
  io.mkdir.mockResolvedValue(undefined)
  io.open.mockRejectedValue(collision)
  const store = new QuestionSettingsStore(() => '/settings')
  await expect(store.set({ timeoutMinutes: 20 })).rejects.toBe(collision)
  expect(io.unlink).not.toHaveBeenCalled()
  await expect(store.shutdown()).resolves.toBeUndefined()
})
