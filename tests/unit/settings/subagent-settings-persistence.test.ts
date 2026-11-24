import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'
import { subagentSettingsFilePath, SubagentSettingsStore } from '../../../src/main/subagent-settings'
import { DEFAULT_SUBAGENT_SETTINGS } from '../../../src/shared/subagents'

const mocks = vi.hoisted(() => ({
  read: vi.fn<typeof import('node:fs/promises').readFile>(),
  publish: vi.fn<typeof import('../../../src/main/atomic-json-file').writeAtomicJson>()
}))
vi.mock('electron', () => { throw new Error('subagent settings must not load Electron') })
vi.mock('node:fs/promises', async (importOriginal) => ({
  ...await importOriginal<typeof import('node:fs/promises')>(), readFile: mocks.read
}))
vi.mock('../../../src/main/atomic-json-file', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../../src/main/atomic-json-file')>(), writeAtomicJson: mocks.publish
}))
let actualRead: typeof import('node:fs/promises').readFile
let publishJson: typeof import('../../../src/main/atomic-json-file').writeAtomicJson
let root: string
let path: string
const selected = {
  ...DEFAULT_SUBAGENT_SETTINGS,
  defaultModel: { provider: 'exact-provider', id: 'exact-model' },
  defaultThinkingLevel: 'high'
}
function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>((done) => { resolve = done })
  return { promise, resolve }
}
beforeAll(async () => {
  ;({ readFile: actualRead } = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises'))
  ;({ writeAtomicJson: publishJson } = await vi.importActual<typeof import('../../../src/main/atomic-json-file')>('../../../src/main/atomic-json-file'))
})
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'pion-subagent-settings-persistence-'))
  path = join(root, 'pion-subagents.json')
  mocks.read.mockReset().mockImplementation(actualRead)
  mocks.publish.mockReset().mockImplementation((file, value, beforePublish) => publishJson(file, value, beforePublish))
})
afterEach(async () => { await rm(root, { recursive: true, force: true }) })

it('uses the injected userData path without accessing it during construction', async () => {
  const resolvePath = vi.fn(() => subagentSettingsFilePath(root))
  const store = new SubagentSettingsStore(resolvePath)
  expect(resolvePath).not.toHaveBeenCalled()
  expect(subagentSettingsFilePath(root)).toBe(join(root, 'pion-subagents.json'))
  await store.set(selected)
  expect(resolvePath).toHaveBeenCalledTimes(1)
  expect(mocks.read).toHaveBeenCalledWith(path, 'utf8')
  expect(mocks.publish).toHaveBeenCalledWith(path, selected, expect.any(Function))
  await expect(store.get()).resolves.toEqual(selected)
  await store.shutdown()
})

it('restores exact saved model and thinking defaults in a fresh store without leaving staging files', async () => {
  const store = new SubagentSettingsStore(() => path)
  await expect(store.get()).resolves.toEqual(DEFAULT_SUBAGENT_SETTINGS)
  await store.set(selected)
  await store.shutdown()
  const reopened = new SubagentSettingsStore(() => path)
  await expect(reopened.get()).resolves.toEqual(selected)
  expect(JSON.parse(await readFile(path, 'utf8'))).toEqual(selected)
  expect(await readdir(root)).toEqual(['pion-subagents.json'])
})

it('merges each field group with the latest committed settings in the same slot', async () => {
  const store = new SubagentSettingsStore(() => path)
  await store.set(selected)
  const limits = { maxParallel: 8, timeoutMinutes: 21, maxTurns: 60, maxResultChars: 2000 }
  const guard = () => {}
  const numeric = store.update(current => ({ ...current, ...limits }), guard)
  const defaults = store.update(current => ({ ...current, defaultThinkingLevel: 'off' }), guard)
  await expect(numeric).resolves.toEqual({ ...selected, ...limits })
  await expect(defaults).resolves.toEqual({ ...selected, ...limits, defaultThinkingLevel: 'off' })
  await store.shutdown()
  expect(JSON.parse(await readFile(path, 'utf8'))).toEqual({ ...selected, ...limits, defaultThinkingLevel: 'off' })
})

it('retains legacy numeric values and inherits missing optional defaults without writing on read', async () => {
  const legacy = { maxParallel: 7, timeoutMinutes: 31, maxTurns: 53, maxResultChars: 18000 }
  const source = JSON.stringify(legacy)
  await writeFile(path, source)
  const store = new SubagentSettingsStore(() => path)
  await expect(store.get()).resolves.toMatchObject({ ...legacy, defaultModel: null, defaultThinkingLevel: null })
  expect(await readFile(path, 'utf8')).toBe(source)
  expect(mocks.publish).not.toHaveBeenCalled()
})

it('orders reads after accepted writes, snapshots input and drains all admitted work on shutdown', async () => {
  const blocked = deferred()
  const entered = deferred()
  mocks.publish.mockImplementationOnce(async (file, value, beforeCommit) => {
    entered.resolve()
    await blocked.promise
    await publishJson(file, value, beforeCommit)
  })
  const store = new SubagentSettingsStore(() => path)
  const input = { ...selected, defaultModel: { ...selected.defaultModel } }
  const first = store.set(input)
  input.defaultModel.id = 'mutated-before-publication'
  input.defaultThinkingLevel = 'low'
  await entered.promise
  const between = store.get()
  const last = { ...selected, maxParallel: 9 }
  const second = store.set(last)
  let drained = false
  const shutdown = store.shutdown().then(() => { drained = true })
  try {
    await expect(store.get()).rejects.toThrow('closed')
    await expect(store.set(selected)).rejects.toThrow('closed')
    expect(drained).toBe(false)
    expect(mocks.publish).toHaveBeenCalledTimes(1)
  } finally { blocked.resolve() }
  const [saved, observed] = await Promise.all([first, between, second, shutdown])
  expect(saved).toEqual(selected)
  expect(observed).toEqual(selected)
  saved.defaultModel!.id = 'mutated-return-value'
  await expect(new SubagentSettingsStore(() => path).get()).resolves.toEqual(last)
  expect(drained).toBe(true)
})

it('waits for an actual admitted read to finish before shutdown settles', async () => {
  await writeFile(path, JSON.stringify(selected))
  const blocked = deferred()
  const entered = deferred()
  mocks.read.mockImplementationOnce(async (...args) => {
    entered.resolve()
    await blocked.promise
    return actualRead(...args)
  })
  const store = new SubagentSettingsStore(() => path)
  const reading = store.get()
  await entered.promise
  let drained = false
  const shutdown = store.shutdown().then(() => { drained = true })
  try {
    await expect(store.get()).rejects.toThrow('closed')
    expect(drained).toBe(false)
  } finally { blocked.resolve() }
  await expect(reading).resolves.toEqual(selected)
  await shutdown
  expect(drained).toBe(true)
})

it.each(['{broken', 'null', JSON.stringify({ ...selected, maxParallel: 0 })])('preserves invalid source and rejects ordinary saves: %s', async (source) => {
  await writeFile(path, source)
  const store = new SubagentSettingsStore(() => path)
  await expect(store.get()).rejects.toThrow()
  await expect(store.set(DEFAULT_SUBAGENT_SETTINGS)).rejects.toThrow()
  expect(await readFile(path, 'utf8')).toBe(source)
  expect(mocks.publish).not.toHaveBeenCalled()
})

it('preserves source on non-ENOENT read failures including permission denial', async () => {
  const source = JSON.stringify(selected)
  await writeFile(path, source)
  const failure = Object.assign(new Error('controlled permission denial'), { code: 'EACCES' })
  const store = new SubagentSettingsStore(() => path)
  mocks.read.mockRejectedValueOnce(failure).mockRejectedValueOnce(failure)
  await expect(store.get()).rejects.toBe(failure)
  await expect(store.set(DEFAULT_SUBAGENT_SETTINGS)).rejects.toBe(failure)
  expect(await readFile(path, 'utf8')).toBe(source)
  expect(mocks.publish).not.toHaveBeenCalled()
})

it('retries a repaired source and preserves it when the owner retires before publication', async () => {
  await writeFile(path, '{broken')
  const store = new SubagentSettingsStore(() => path)
  await expect(store.get()).rejects.toThrow()
  await expect(store.set(DEFAULT_SUBAGENT_SETTINGS)).rejects.toThrow()
  const source = JSON.stringify(selected)
  await writeFile(path, source)
  await expect(store.get()).resolves.toEqual(selected)
  let current = true
  mocks.publish.mockImplementationOnce(async (file, value, beforePublish) => {
    current = false
    await publishJson(file, value, beforePublish)
  })
  await expect(store.set(DEFAULT_SUBAGENT_SETTINGS, () => {
    if (!current) throw new Error('retired owner')
  })).rejects.toMatchObject({ cause: { message: 'retired owner' } })
  expect(await readFile(path, 'utf8')).toBe(source)
  expect(await readdir(root)).toEqual(['pion-subagents.json'])
  await store.set(DEFAULT_SUBAGENT_SETTINGS)
  await expect(store.get()).resolves.toEqual(DEFAULT_SUBAGENT_SETTINGS)
})

it('retains a prior valid configuration when publication fails and permits a later explicit save', async () => {
  const source = JSON.stringify(selected)
  await writeFile(path, source)
  const store = new SubagentSettingsStore(() => path)
  const failure = new Error('controlled publication failure')
  mocks.publish.mockRejectedValueOnce(failure)
  await expect(store.set(DEFAULT_SUBAGENT_SETTINGS)).rejects.toBe(failure)
  await expect(store.get()).resolves.toEqual(selected)
  expect(await readFile(path, 'utf8')).toBe(source)
  await store.set(DEFAULT_SUBAGENT_SETTINGS)
  await expect(new SubagentSettingsStore(() => path).get()).resolves.toEqual(DEFAULT_SUBAGENT_SETTINGS)
})

it.each(['load', 'queued', 'precommit'] as const)('preserves the source when its owner retires during %s', async (phase) => {
  const source = JSON.stringify(selected)
  await writeFile(path, source)
  const entered = deferred()
  const blocked = deferred()
  let current = true
  const assertCurrent = () => { if (!current) throw new Error('retired owner') }
  const store = new SubagentSettingsStore(() => path)
  if (phase !== 'precommit') {
    mocks.read.mockImplementationOnce(async (...args) => {
      entered.resolve()
      await blocked.promise
      return actualRead(...args)
    })
  } else {
    mocks.publish.mockImplementationOnce((file, value, beforeCommit) => publishJson(file, value, () => {
      current = false
      beforeCommit?.()
    }))
  }
  const preceding = phase === 'queued' ? store.get() : undefined
  const saving = store.set(DEFAULT_SUBAGENT_SETTINGS, assertCurrent)
  const rejected = expect(saving).rejects.toThrow(phase === 'precommit' ? 'retired before commit' : 'retired owner')
  if (phase !== 'precommit') {
    await entered.promise
    current = false
    blocked.resolve()
  }
  await preceding
  await rejected
  expect(await readFile(path, 'utf8')).toBe(source)
  expect(await readdir(root)).toEqual(['pion-subagents.json'])
  if (phase !== 'precommit') expect(mocks.publish).not.toHaveBeenCalled()
  await store.shutdown()
})

it('rejects the retired UI receipt while preserving successful atomic publication', async () => {
  let current = true
  const assertCurrent = vi.fn(() => { if (!current) throw new Error('retired owner') })
  mocks.publish.mockImplementationOnce(async (file, value, beforeCommit) => {
    await publishJson(file, value, beforeCommit)
    current = false
  })
  const store = new SubagentSettingsStore(() => path)
  await expect(store.set(selected, assertCurrent)).rejects.toThrow('retired owner')
  expect(current).toBe(false)
  expect(JSON.parse(await readFile(path, 'utf8'))).toEqual(selected)
  await store.shutdown()
})
