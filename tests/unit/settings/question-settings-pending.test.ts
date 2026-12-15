import { afterEach, expect, it, vi } from 'vitest'
import { deferred } from '../support/deferred'
import { QuestionSettingsStore } from '../../../src/main/question-settings'
import { readRuntimeQuestionSettings } from '../../../src/main/agent/ask-user'

const io = vi.hoisted(() => ({
  readFile: vi.fn(), open: vi.fn(), mkdir: vi.fn(), writeFile: vi.fn(), rename: vi.fn(), unlink: vi.fn()
}))
vi.mock('node:fs/promises', () => io)
afterEach(() => { vi.useRealTimers(); vi.unstubAllEnvs(); vi.resetAllMocks() })

const file = (timeoutMinutes: number | null = 10) => JSON.stringify({ timeoutMinutes })
function writing() {
  const staged = { writeFile: io.writeFile, sync: vi.fn(), close: vi.fn() }
  io.readFile.mockResolvedValue(file())
  io.open.mockResolvedValue(staged)
  return staged
}

it('propagates path-provider ENOENT without accessing a fallback', async () => {
  const failure = Object.assign(new Error('profile unavailable'), { code: 'ENOENT' })
  const store = new QuestionSettingsStore(() => { throw failure })
  await expect(store.get()).rejects.toBe(failure)
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toBe(failure)
  expect(io.readFile).not.toHaveBeenCalled()
  expect(io.open).not.toHaveBeenCalled()
  await store.shutdown()
})

it('requires the live question owner in managed runtime mode without reading an old file', async () => {
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/isolated/old-questions.json')
  await expect(readRuntimeQuestionSettings()).rejects.toThrow('所属 owner 端口尚未接线')
  expect(io.readFile).not.toHaveBeenCalled()
  expect(io.open).not.toHaveBeenCalled()
})

it('uses defaults when the settings file is missing', async () => {
  const path = '/isolated/pion-questions.json'
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', path)
  io.readFile.mockRejectedValue(Object.assign(new Error('missing file'), { code: 'ENOENT' }))
  const store = new QuestionSettingsStore(() => path)
  await expect(store.get()).resolves.toEqual({ timeoutMinutes: 10 })
  await expect(readRuntimeQuestionSettings()).resolves.toEqual({ timeoutMinutes: 10 })
  expect(io.readFile).toHaveBeenCalledWith(path, 'utf8')
  expect(io.open).not.toHaveBeenCalled()
  await store.shutdown()
})

it.each(['EIO', 'EACCES'] as const)('propagates a %s read failure without staging a replacement', async code => {
  const failure = Object.assign(new Error('read failed'), { code })
  io.readFile.mockRejectedValue(failure)
  const store = new QuestionSettingsStore(() => '/settings')
  await expect(store.get()).rejects.toBe(failure)
  await expect(store.set({ timeoutMinutes: null })).rejects.toBe(failure)
  expect(io.open).not.toHaveBeenCalled()
  await store.shutdown()
})

it.each(['EIO', 'EACCES'] as const)('runtime reports the settings error for %s', async code => {
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/settings')
  io.readFile.mockRejectedValue(Object.assign(new Error('read failed'), { code }))
  await expect(readRuntimeQuestionSettings()).rejects.toThrow('无法读取 AI 提问设置')
  expect(io.readFile).toHaveBeenCalledOnce()
})

it('requires an explicit path provider', async () => {
  // @ts-expect-error the store requires an explicit path provider
  const store = new QuestionSettingsStore()
  await expect(store.get()).rejects.toThrow()
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow()
  expect(io.readFile).not.toHaveBeenCalled()
  expect(io.open).not.toHaveBeenCalled()
})

it('serializes an admitted read, save and following read through shutdown', async () => {
  writing()
  const initial = deferred<string>()
  let current = file(10)
  io.readFile.mockReturnValueOnce(initial.promise).mockImplementation(async () => current)
  io.rename.mockImplementation(async () => { current = io.writeFile.mock.calls[0][0] })
  const store = new QuestionSettingsStore(() => '/settings')
  const oldRead = store.get()
  const saving = store.set({ timeoutMinutes: 20 })
  const afterSave = store.get()
  const closing = store.shutdown()
  await expect(store.get()).rejects.toThrow('closed')
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow('closed')
  expect(io.readFile).toHaveBeenCalledOnce()
  expect(io.open).not.toHaveBeenCalled()
  initial.resolve(current)
  await expect(oldRead).resolves.toEqual({ timeoutMinutes: 10 })
  await expect(saving).resolves.toEqual({ timeoutMinutes: 20 })
  await expect(afterSave).resolves.toEqual({ timeoutMinutes: 20 })
  await closing
  expect(io.rename).toHaveBeenCalledOnce()
})

it.each(['store', 'runtime'])('shares a slow %s read until real settlement, then reads again', async source => {
  vi.useFakeTimers()
  vi.stubEnv('PION_QUESTION_SETTINGS_FILE', '/settings')
  const store = new QuestionSettingsStore(() => '/settings')
  const read = source === 'store' ? () => store.get() : readRuntimeQuestionSettings
  const pending = deferred<string>()
  io.readFile.mockReturnValueOnce(pending.promise).mockResolvedValue(file(20))
  const first = read()
  await vi.advanceTimersByTimeAsync(5000)
  const second = read()
  expect(io.readFile).toHaveBeenCalledOnce()
  pending.resolve(file())
  const [a, b] = await Promise.all([first, second])
  expect(a).toEqual({ timeoutMinutes: 10 })
  expect(a).toEqual(b)
  expect(a).not.toBe(b)
  await expect(read()).resolves.toEqual({ timeoutMinutes: 20 })
  expect(io.readFile).toHaveBeenCalledTimes(2)
  await store.shutdown()
})

it('drains a slow admitted write before shutdown without imposing a UI timeout', async () => {
  vi.useFakeTimers()
  const staged = writing()
  const pending = deferred()
  io.writeFile.mockReturnValue(pending.promise)
  const store = new QuestionSettingsStore(() => '/settings')
  const saving = store.set({ timeoutMinutes: null })
  await vi.advanceTimersByTimeAsync(5000)
  await expect(store.set({ timeoutMinutes: 10 })).rejects.toThrow('仍在保存')
  let drained = false
  const closing = store.shutdown().then(() => { drained = true })
  await vi.advanceTimersByTimeAsync(0)
  expect(drained).toBe(false)
  expect(io.rename).not.toHaveBeenCalled()
  pending.resolve()
  await expect(saving).resolves.toEqual({ timeoutMinutes: null })
  await closing
  expect(staged.sync).toHaveBeenCalledOnce()
  expect(staged.close).toHaveBeenCalledOnce()
  expect(io.rename).toHaveBeenCalledOnce()
  expect(io.unlink).not.toHaveBeenCalled()
  expect(drained).toBe(true)
})

it('reports staging close failure without publishing or removing the unconfirmed file', async () => {
  const staged = writing(), failure = new Error('close failed')
  staged.close.mockRejectedValue(failure)
  const store = new QuestionSettingsStore(() => '/settings')
  await expect(store.set({ timeoutMinutes: 20 })).rejects.toBe(failure)
  expect(io.rename).not.toHaveBeenCalled()
  expect(io.unlink).not.toHaveBeenCalled()
  await expect(store.get()).resolves.toEqual({ timeoutMinutes: 10 })
  await store.shutdown()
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
