import { afterEach, expect, it, vi } from 'vitest'
const io = vi.hoisted(() => ({ open: vi.fn(), mkdir: vi.fn(), writeFile: vi.fn(), rename: vi.fn(), unlink: vi.fn() }))
vi.mock('node:fs/promises', () => io)
import { QuestionSettingsStore } from '../../../src/main/question-settings'
import { readRuntimeQuestionSettings } from '../../../src/main/agent/ask-user'

afterEach(() => { vi.useRealTimers(); vi.unstubAllEnvs(); vi.resetAllMocks() })
function writeHandle() {
  return { writeFile: io.writeFile, sync: vi.fn().mockResolvedValue(undefined), close: vi.fn().mockResolvedValue(undefined) }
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
function writing() {
  const staged = writeHandle()
  io.mkdir.mockResolvedValue(undefined)
  io.unlink.mockResolvedValue(undefined)
  io.writeFile.mockResolvedValue(undefined)
  io.rename.mockResolvedValue(undefined)
  io.open.mockImplementation(async (_path, flags) => flags === 'r' ? file() : staged)
  return staged
}

it('propagates path-provider ENOENT without accessing a fallback', async () => {
  const failure = Object.assign(new Error('profile unavailable'), { code: 'ENOENT' })
  const store = new QuestionSettingsStore(() => { throw failure })
  await expect(store.get()).rejects.toBe(failure)
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toBe(failure)
  expect(io.open).not.toHaveBeenCalled()
  await store.shutdown()
})

it('requires the live question owner in managed runtime mode without reading an old file', async () => {
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/isolated/old-questions.json')
  await expect(readRuntimeQuestionSettings()).rejects.toThrow('所属 owner 端口尚未接线')
  expect(io.open).not.toHaveBeenCalled()
})

it('uses defaults only for an ENOENT returned by open', async () => {
  io.open.mockRejectedValue(Object.assign(new Error('missing file'), { code: 'ENOENT' }))
  const store = new QuestionSettingsStore(() => '/isolated/pion-questions.json')
  await expect(store.get()).resolves.toEqual({ timeoutMinutes: 10 })
  expect(io.open).toHaveBeenCalledWith('/isolated/pion-questions.json', 'r')
  await store.shutdown()
})

it.each(['read', 'close'] as const)('propagates %s ENOENT after successful open', async stage => {
  const failure = Object.assign(new Error(`${stage} failed`), { code: 'ENOENT' })
  const handle = file()
  handle[stage].mockRejectedValue(failure)
  io.open.mockResolvedValue(handle)
  const store = new QuestionSettingsStore(() => '/isolated/pion-questions.json')
  await expect(store.get()).rejects.toBe(failure)
  expect(handle.close).toHaveBeenCalledTimes(1)
  await store.shutdown()
})

it.each(['read', 'close'] as const)('runtime rejects %s ENOENT after successful open', async stage => {
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/isolated/pion-questions.json')
  const failure = Object.assign(new Error(`${stage} failed`), { code: 'ENOENT' })
  const handle = file()
  handle[stage].mockRejectedValue(failure)
  io.open.mockResolvedValue(handle)
  await expect(readRuntimeQuestionSettings()).rejects.toThrow('无法读取 AI 提问设置')
  expect(handle.close).toHaveBeenCalledTimes(1)
})

it('requires an explicit path provider', async () => {
  // @ts-expect-error the store requires an explicit path provider
  const store = new QuestionSettingsStore()
  await expect(store.get()).rejects.toThrow()
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow()
  expect(io.open).not.toHaveBeenCalled()
})

it('serializes an admitted read, save and following read through shutdown', async () => {
  const staged = writing()
  io.open.mockImplementation(async (_path, flags) => flags === 'r' ? file(20) : staged)
  let finish!: (handle: ReturnType<typeof file>) => void
  let entered!: () => void
  const started = new Promise<void>(resolve => { entered = resolve })
  io.open.mockImplementationOnce(() => { entered(); return new Promise(resolve => { finish = resolve }) })
  const store = new QuestionSettingsStore(() => '/settings')
  const oldRead = store.get()
  await started
  const saving = store.set({ timeoutMinutes: 20 })
  const afterSave = store.get()
  const closing = store.shutdown()
  await expect(store.get()).rejects.toThrow('closed')
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow('closed')
  expect(io.open).toHaveBeenCalledTimes(1)
  finish(file(10))
  await expect(oldRead).resolves.toEqual({ timeoutMinutes: 10 })
  await expect(saving).resolves.toEqual({ timeoutMinutes: 20 })
  await expect(afterSave).resolves.toEqual({ timeoutMinutes: 20 })
  await closing
  expect(io.rename).toHaveBeenCalledTimes(1)
})

it('retains the shared actual read after its UI deadline until late open and close', async () => {
  vi.useFakeTimers()
  let finish!: (handle: ReturnType<typeof file>) => void
  io.open.mockImplementation(() => new Promise(resolve => { finish = resolve }))
  const store = new QuestionSettingsStore(() => '/settings')
  const rejected = expect(store.get()).rejects.toThrow('超时')
  await vi.advanceTimersByTimeAsync(5000)
  await rejected
  const second = store.get()
  let drained = false
  const closing = store.shutdown().then(() => { drained = true })
  expect(io.open).toHaveBeenCalledTimes(1)
  expect(drained).toBe(false)
  const handle = file()
  finish(handle)
  await expect(second).resolves.toEqual({ timeoutMinutes: 10 })
  await closing
  expect(handle.close).toHaveBeenCalledOnce()
  expect(drained).toBe(true)
})

it('runtime retains its process-wide read slot through an actual late operation', async () => {
  vi.useFakeTimers()
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/settings')
  let finish!: (handle: ReturnType<typeof file>) => void
  io.open.mockImplementation(() => new Promise(resolve => { finish = resolve }))
  const rejected = expect(readRuntimeQuestionSettings()).rejects.toThrow('超时')
  await vi.advanceTimersByTimeAsync(5000)
  await rejected
  await expect(readRuntimeQuestionSettings()).rejects.toThrow('仍在读取')
  const handle = file()
  finish(handle)
  await vi.advanceTimersByTimeAsync(0)
  expect(handle.close).toHaveBeenCalledOnce()
  io.open.mockResolvedValue(file())
  await expect(readRuntimeQuestionSettings()).resolves.toEqual({ timeoutMinutes: 10 })
})

it('waits for an expired staged write, then rejects publication before rename', async () => {
  vi.useFakeTimers()
  const staged = writing()
  let finish!: () => void
  io.writeFile.mockImplementation(() => new Promise<void>(resolve => { finish = resolve }))
  const store = new QuestionSettingsStore(() => '/settings')
  const rejected = expect(store.set({ timeoutMinutes: null })).rejects.toThrow('超时')
  await vi.advanceTimersByTimeAsync(5000)
  await rejected
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow('仍在保存')
  const closing = store.shutdown()
  finish()
  await closing
  expect(staged.sync).toHaveBeenCalledOnce()
  expect(staged.close).toHaveBeenCalledOnce()
  expect(io.rename).not.toHaveBeenCalled()
  expect(io.unlink).toHaveBeenCalledOnce()
})

it('allows an explicit reread after a settled close rejection', async () => {
  const handle = file(), failure = new Error('close failed')
  handle.close.mockRejectedValue(failure)
  io.open.mockResolvedValueOnce(handle).mockResolvedValueOnce(file(20))
  const store = new QuestionSettingsStore(() => '/settings')
  await expect(store.get()).rejects.toBe(failure)
  await expect(store.get()).resolves.toEqual({ timeoutMinutes: 20 })
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it('rechecks the captured owner after staged close and before publication', async () => {
  const staged = writing(), failure = new Error('owner changed')
  let current = true
  staged.close.mockImplementation(async () => { current = false })
  const store = new QuestionSettingsStore(() => '/settings')
  await expect(store.set({ timeoutMinutes: 20 }, () => { if (!current) throw failure }))
    .rejects.toMatchObject({ cause: failure })
  expect(io.rename).not.toHaveBeenCalled()
  expect(io.unlink).toHaveBeenCalledOnce()
  await store.shutdown()
})
