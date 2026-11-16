import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { AppSettings } from '../../../src/main/app-settings'

const mocks = vi.hoisted(() => ({
  publish: vi.fn<typeof import('../../../src/main/atomic-json-file').writeAtomicJson>()
}))
vi.mock('../../../src/main/atomic-json-file', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../../src/main/atomic-json-file')>(), writeAtomicJson: mocks.publish
}))
let publishJson: typeof import('../../../src/main/atomic-json-file').writeAtomicJson
let directory: string
let file: string
function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>((done) => { resolve = done })
  return { promise, resolve }
}

beforeAll(async () => {
  ;({ writeAtomicJson: publishJson } = await vi.importActual<typeof import('../../../src/main/atomic-json-file')>('../../../src/main/atomic-json-file'))
})
beforeEach(async () => {
  directory = await mkdtemp(join(tmpdir(), 'pion-usage-preference-'))
  file = join(directory, 'pion-settings.json')
  mocks.publish.mockReset().mockImplementation(publishJson)
})
afterEach(async () => { await rm(directory, { recursive: true, force: true }) })

describe('persistent usage preferences', () => {
  it('defaults to day one and merges serialized settings without losing unknown fields across restart', async () => {
    const session = resolve('/project/session.jsonl')
    const source = {
      futureSetting: { preserved: true }, windowEffectsEnabled: true,
      completionNotificationsEnabled: false,
      sessionModels: { [session]: { provider: 'example', modelId: 'original', future: 'preserved' } }
    }
    await writeFile(file, JSON.stringify(source))
    const store = new AppSettings(file)
    await store.load()
    expect(store.usageBillingStartDay).toBe(1)
    await Promise.all([
      store.setUsageBillingStartDay(31), store.setUsageBackgroundCollectionEnabled(false),
      store.setWindowEffectsEnabled(false), store.setCompletionNotificationsEnabled(true),
      store.setSessionModel(resolve('/project/other.jsonl'), { provider: 'example', modelId: 'other' })
    ])
    const saved = JSON.parse(await readFile(file, 'utf8'))
    expect(saved).toMatchObject({
      ...source, windowEffectsEnabled: false, completionNotificationsEnabled: true,
      usageBillingStartDay: 31, usageBackgroundCollectionEnabled: false
    })
    await store.shutdown()
    const restarted = new AppSettings(file)
    await restarted.load()
    expect(restarted.usageBillingStartDay).toBe(31)
    expect(restarted.usageBackgroundCollectionEnabled).toBe(false)
    expect(restarted.getSessionModel(session)).toMatchObject(source.sessionModels[session])
    await restarted.setUsageBillingStartDay(1)
    expect(JSON.parse(await readFile(file, 'utf8')).futureSetting).toEqual(source.futureSetting)
  })

  it.each([0, -1, 32, 1.5, NaN, Infinity])('rejects invalid day %s without loading or publishing', async (day) => {
    const raw = '{preserve-unread-source'
    await writeFile(file, raw)
    const store = new AppSettings(file)
    await expect(store.setUsageBillingStartDay(day)).rejects.toThrow('usageBillingStartDay')
    expect(await readFile(file, 'utf8')).toBe(raw)
    expect(mocks.publish).not.toHaveBeenCalled()
  })

  it.each(['{broken', '{"usageBillingStartDay":0}', '{"usageBillingStartDay":32}', '{"usageBillingStartDay":1.5}', '{"usageBillingStartDay":"1"}', '{"usageBillingStartDay":null}'])('preserves bad initial source: %s', async (raw) => {
    await writeFile(file, raw)
    const store = new AppSettings(file)
    await expect(store.load()).rejects.toThrow()
    await expect(store.setUsageBillingStartDay(20)).rejects.toThrow()
    await expect(store.setUsageBackgroundCollectionEnabled(false)).rejects.toThrow()
    expect(store.usageBillingStartDay).toBe(1)
    expect(await readFile(file, 'utf8')).toBe(raw)
    expect(mocks.publish).not.toHaveBeenCalled()
  })

  it('preserves source and cache after publication failure and permits a later serialized patch', async () => {
    const raw = '{"usageBillingStartDay":8,"future":42}\n'
    await writeFile(file, raw)
    const store = new AppSettings(file)
    await store.load()
    mocks.publish.mockRejectedValueOnce(new Error('publication failed'))
    await expect(store.setUsageBillingStartDay(20)).rejects.toThrow('publication failed')
    expect(store.usageBillingStartDay).toBe(8)
    expect(await readFile(file, 'utf8')).toBe(raw)
    await store.setUsageBackgroundCollectionEnabled(false)
    expect(JSON.parse(await readFile(file, 'utf8'))).toEqual({
      usageBillingStartDay: 8, future: 42, usageBackgroundCollectionEnabled: false
    })
  })

  it('rejects a retired owner when its queued patch starts', async () => {
    const store = new AppSettings(file)
    const started = deferred()
    const release = deferred()
    mocks.publish.mockImplementationOnce(async (...args) => {
      started.resolve()
      await release.promise
      await publishJson(...args)
    })
    const first = store.setWindowEffectsEnabled(true)
    await started.promise
    let current = true
    const pending = store.setUsageBillingStartDay(10, () => { if (!current) throw new Error('retired owner') })
    const rejected = expect(pending).rejects.toThrow('retired owner')
    current = false
    release.resolve()
    await Promise.all([first, rejected])
    expect(mocks.publish).toHaveBeenCalledTimes(1)
    expect(store.usageBillingStartDay).toBe(1)
    expect(JSON.parse(await readFile(file, 'utf8'))).toEqual({ windowEffectsEnabled: true })
  })

  it.each(['billing', 'background'] as const)('rechecks %s owner after real staging close and preserves original bytes on retirement', async (preference) => {
    const raw = '{"usageBillingStartDay":8,"usageBackgroundCollectionEnabled":true,"future":42}\n'
    await writeFile(file, raw)
    const store = new AppSettings(file)
    await store.load()
    let checks = 0
    const guard = () => {
      checks++
      if (checks === 3) throw new Error('retired before commit')
    }
    const pending = preference === 'billing'
      ? store.setUsageBillingStartDay(20, guard)
      : store.setUsageBackgroundCollectionEnabled(false, guard)
    await expect(pending).rejects.toThrow('retired before commit')
    expect(checks).toBe(3)
    expect(store.usageBillingStartDay).toBe(8)
    expect(store.usageBackgroundCollectionEnabled).toBe(true)
    expect(await readFile(file, 'utf8')).toBe(raw)
    expect(await readdir(directory)).toEqual(['pion-settings.json'])
  })

  it('retains successful publication and rejects retired adoption while shutdown waits for the original promise', async () => {
    const store = new AppSettings(file)
    const published = deferred()
    const release = deferred()
    let current = true
    mocks.publish.mockImplementationOnce(async (...args) => {
      await publishJson(...args)
      current = false
      published.resolve()
      await release.promise
    })
    const pending = store.setUsageBillingStartDay(25, () => { if (!current) throw new Error('retired') })
    const rejected = expect(pending).rejects.toThrow('retired')
    await published.promise
    let drained = false
    const closing = store.shutdown().then(() => { drained = true })
    expect(store.usageBillingStartDay).toBe(1)
    expect(JSON.parse(await readFile(file, 'utf8')).usageBillingStartDay).toBe(25)
    expect(drained).toBe(false)
    await expect(store.setUsageBillingStartDay(2)).rejects.toThrow('closed')
    release.resolve()
    await Promise.all([rejected, closing])
    expect(store.usageBillingStartDay).toBe(25)
    expect(drained).toBe(true)
  })
})
