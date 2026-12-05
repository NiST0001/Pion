import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { AppSettings as HostIndependentAppSettings } from '../../../src/main/app-settings'

const mocks = vi.hoisted(() => ({
  userData: '',
  publish: vi.fn<typeof import('../../../src/main/atomic-json-file').writeAtomicJson>()
}))
vi.mock('../../../src/main/atomic-json-file', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../../src/main/atomic-json-file')>(), writeAtomicJson: mocks.publish
}))
let publishJson: typeof import('../../../src/main/atomic-json-file').writeAtomicJson
const path = () => join(mocks.userData, 'pion-settings.json')
class AppSettings extends HostIndependentAppSettings {
  constructor() { super(path()) }
}
const modelPath = resolve('/project/session.jsonl')
const model = { provider: 'example', modelId: 'original' }

beforeAll(async () => {
  ;({ writeAtomicJson: publishJson } = await vi.importActual<typeof import('../../../src/main/atomic-json-file')>('../../../src/main/atomic-json-file'))
})
beforeEach(async () => {
  mocks.userData = await mkdtemp(join(tmpdir(), 'pion-app-settings-'))
  mocks.publish.mockReset().mockImplementation((file, value, beforePublish) => publishJson(file, value, beforePublish))
})
afterEach(async () => { await rm(mocks.userData, { recursive: true, force: true }) })

describe('application settings persistence', () => {
  it('uses the full path fixed at construction for later reads and writes', async () => {
    let selectedPath = join(mocks.userData, 'custom-settings.json')
    const originalPath = selectedPath
    await writeFile(originalPath, JSON.stringify({ completionNotificationsEnabled: false }))
    const store = new HostIndependentAppSettings(selectedPath)
    selectedPath = join(mocks.userData, 'other-settings.json')
    await writeFile(selectedPath, JSON.stringify({ completionNotificationsEnabled: true }))
    await store.load()
    expect(store.completionNotificationsEnabled).toBe(false)
    await store.setWindowEffectsEnabled(true)
    expect(mocks.publish).toHaveBeenCalledWith(originalPath, {
      completionNotificationsEnabled: false, windowEffectsEnabled: true
    }, expect.any(Function))
    expect(JSON.parse(await readFile(selectedPath, 'utf8'))).toEqual({ completionNotificationsEnabled: true })
    expect(JSON.parse(await readFile(originalPath, 'utf8'))).toEqual({
      completionNotificationsEnabled: false, windowEffectsEnabled: true
    })
  })

  it.each(['{broken', 'null', '{"windowEffectsEnabled":"yes"}', '{"sessionModels":[]}'])('preserves corrupt source without allowing a default write: %s', async (raw) => {
    await writeFile(path(), raw)
    const store = new AppSettings()
    await expect(store.load()).rejects.toThrow()
    await expect(store.setCompletionNotificationsEnabled(false)).rejects.toThrow()
    expect(await readFile(path(), 'utf8')).toBe(raw)
    expect(mocks.publish).not.toHaveBeenCalled()
  })

  it('keeps non-missing read failures visible and blocks writes until a successful read', async () => {
    await mkdir(path())
    await writeFile(join(path(), 'preserved'), 'original')
    const store = new AppSettings()
    await expect(store.load()).rejects.toThrow()
    await expect(store.setWindowEffectsEnabled(true)).rejects.toThrow()
    expect(await readFile(join(path(), 'preserved'), 'utf8')).toBe('original')
    expect(mocks.publish).not.toHaveBeenCalled()
    await rm(path(), { recursive: true })
    await writeFile(path(), JSON.stringify({ completionNotificationsEnabled: false }))
    await store.setWindowEffectsEnabled(true)
    expect(store.completionNotificationsEnabled).toBe(false)
  })

  it('retains every previous value and source after failed setting/model mutations', async () => {
    const original = {
      completionNotificationsEnabled: false, windowEffectsEnabled: true,
      usageBackgroundCollectionEnabled: false, sessionModels: { [modelPath]: model }
    }
    const source = JSON.stringify(original)
    await writeFile(path(), source)
    const store = new AppSettings()
    await store.load()
    const failure = new Error('controlled publication failure')
    mocks.publish.mockRejectedValue(failure)
    const results = await Promise.allSettled([
      store.setCompletionNotificationsEnabled(true), store.setWindowEffectsEnabled(false),
      store.setUsageBackgroundCollectionEnabled(true),
      store.setSessionModel(modelPath, { ...model, modelId: 'new' }), store.deleteSessionModel(modelPath)
    ])
    expect(results).toEqual(Array.from({ length: 5 }, () => ({ status: 'rejected', reason: failure })))
    expect(store.completionNotificationsEnabled).toBe(false)
    expect(store.windowEffectsEnabled).toBe(true)
    expect(store.usageBackgroundCollectionEnabled).toBe(false)
    expect(store.getSessionModel(modelPath)).toEqual(model)
    expect(await readFile(path(), 'utf8')).toBe(source)
    mocks.publish.mockImplementation((file, value, beforePublish) => publishJson(file, value, beforePublish))
    await store.setCompletionNotificationsEnabled(true)
    expect(JSON.parse(await readFile(path(), 'utf8'))).toEqual({ ...original, completionNotificationsEnabled: true })
  })

  it('merges queued patches only after publication and waits for actual admitted work on shutdown', async () => {
    const extra = { futureSetting: { preserved: true } }
    await writeFile(path(), JSON.stringify({ ...extra, sessionModels: { [modelPath]: model } }))
    const store = new AppSettings()
    await store.load()
    let release!: () => void
    let entered!: () => void
    const blocked = new Promise<void>((resolve) => { release = resolve })
    const started = new Promise<void>((resolve) => { entered = resolve })
    mocks.publish.mockImplementationOnce(async (file, value) => {
      entered()
      await blocked
      await publishJson(file, value)
    })
    const first = store.setWindowEffectsEnabled(true)
    await started
    const updates = [
      first, store.setUsageBackgroundCollectionEnabled(false),
      store.setCompletionNotificationsEnabled(false),
      store.setSessionModel(modelPath, { ...model, modelId: 'new' }), store.load()
    ]
    let drained = false
    const shutdown = store.shutdown().then(() => { drained = true })
    await expect(store.setWindowEffectsEnabled(false)).rejects.toThrow('closed')
    expect(store.windowEffectsEnabled).toBe(false)
    expect(store.usageBackgroundCollectionEnabled).toBe(true)
    expect(mocks.publish).toHaveBeenCalledTimes(1)
    expect(drained).toBe(false)
    release()
    await Promise.all([...updates, shutdown])
    expect(JSON.parse(await readFile(path(), 'utf8'))).toEqual({
      ...extra, windowEffectsEnabled: true, usageBackgroundCollectionEnabled: false,
      completionNotificationsEnabled: false, sessionModels: { [modelPath]: { ...model, modelId: 'new' } }
    })
    expect(store.windowEffectsEnabled).toBe(true)
    expect(drained).toBe(true)
  })

  it('rechecks the owner after staging closes and preserves both source and cache on refusal', async () => {
    const source = JSON.stringify({ completionNotificationsEnabled: false })
    await writeFile(path(), source)
    const store = new AppSettings()
    await store.load()
    let current = true
    const assertCurrent = () => { if (!current) throw new Error('retired owner') }
    mocks.publish.mockImplementationOnce(async (file, value, beforePublish) => {
      current = false
      await publishJson(file, value, beforePublish)
    })
    await expect(store.setCompletionNotificationsEnabled(true, assertCurrent)).rejects.toMatchObject({
      message: 'JSON publication retired before commit', cause: expect.objectContaining({ message: 'retired owner' })
    })
    expect(store.completionNotificationsEnabled).toBe(false)
    expect(await readFile(path(), 'utf8')).toBe(source)
    expect(await readdir(mocks.userData)).toEqual(['pion-settings.json'])
  })

  it('cleans a closed staging file after a failed atomic replacement while preserving the source', async () => {
    await mkdir(path())
    await writeFile(join(path(), 'preserved'), 'original')
    await expect(publishJson(path(), { windowEffectsEnabled: true })).rejects.toThrow()
    expect(await readFile(join(path(), 'preserved'), 'utf8')).toBe('original')
    expect(await readdir(mocks.userData)).toEqual(['pion-settings.json'])
  })
})
