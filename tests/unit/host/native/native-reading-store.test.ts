import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { NativeReadingStore } from '../../../../src/host/native/conversation/reading-store'
import { parseNativeReadingParams } from '../../../../src/shared/desktop-protocol/native-reading'

const mocks = vi.hoisted(() => ({
  publish: vi.fn<(file: string, value: unknown, beforeCommit?: () => void) => Promise<void>>()
}))
vi.mock('../../../../src/main/atomic-json-file', async importOriginal => ({
  ...await importOriginal<typeof import('../../../../src/main/atomic-json-file')>(),
  writeAtomicJson: mocks.publish
}))
let actual: typeof import('../../../../src/main/atomic-json-file')
beforeAll(async () => {
  actual = await vi.importActual<typeof import('../../../../src/main/atomic-json-file')>('../../../../src/main/atomic-json-file')
})
let directory: string
let file: string
const target = { cwd: '/project', sessionPath: '/isolated/sessions/a.jsonl', selectionRevision: 1 }
const position = { entryId: 'sdk-user-entry', offset: 12.5, follow: false }
const get = (t = target): string => JSON.stringify({ target: t })
const set = (p = position, t = target): string => JSON.stringify({ target: t, position: p })
const current = (): void => undefined

beforeEach(async () => {
  directory = await mkdtemp(join(tmpdir(), 'pion-native-reading-'))
  file = join(directory, 'pion-native-reading.json')
  mocks.publish.mockReset().mockImplementation(actual.writeAtomicJson)
})
afterEach(async () => { await rm(directory, { recursive: true, force: true }) })

describe('native display-only reading profile', () => {
  it('leaves missing reads unwritten and restores exact cwd/path across instances', async () => {
    const store = new NativeReadingStore(file)
    expect(await store.get(get(), current)).toEqual({ target, position: null })
    await expect(readFile(file)).rejects.toMatchObject({ code: 'ENOENT' })
    await store.set(set(), current)
    await store.shutdown()
    const restored = new NativeReadingStore(file)
    const revised = { ...target, selectionRevision: 9 }
    expect(await restored.get(get(revised), current)).toEqual({ target: revised, position })
    expect((await restored.get(get({ ...target, cwd: '/other' }), current)).position).toBeNull()
    expect(JSON.parse(await readFile(file, 'utf8'))).toEqual({
      version: 1, records: [{ cwd: target.cwd, sessionPath: target.sessionPath, position }]
    })
    await restored.shutdown()
  })

  it.each(['{broken', '{"version":1,"records":[],"records":[]}', '{"version":1,"records":{}}'])(
    'retains failed initial source and blocks writes: %s', async raw => {
      await writeFile(file, raw)
      const store = new NativeReadingStore(file)
      await expect(store.get(get(), current)).rejects.toThrow()
      await expect(store.set(set(), current)).rejects.toThrow()
      expect(await readFile(file, 'utf8')).toBe(raw)
      expect(mocks.publish).not.toHaveBeenCalled()
      await store.shutdown()
    })

  it('serializes reads behind actual publication and waits for accepted I/O at shutdown', async () => {
    let release!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    let started!: () => void
    const entered = new Promise<void>(resolve => { started = resolve })
    mocks.publish.mockImplementation(async (path, value) => {
      started()
      await gate
      await actual.writeAtomicJson(path, value)
    })
    const store = new NativeReadingStore(file)
    const old = store.get(get(), current)
    const saving = store.set(set(), current)
    const latest = store.get(get(), current)
    await entered
    let stopped = false
    const shutdown = store.shutdown().then(() => { stopped = true })
    await expect(store.get(get(), current)).rejects.toThrow('retired')
    expect(stopped).toBe(false)
    release()
    expect((await old).position).toBeNull()
    await saving
    expect((await latest).position).toEqual(position)
    await shutdown
  })

  it('ends a rejected atomic save locally and permits an explicit retry', async () => {
    const store = new NativeReadingStore(file)
    await store.set(set(), current)
    mocks.publish.mockRejectedValueOnce(Object.assign(new Error('close unknown'), { closeUnknown: true }))
    await expect(store.set(set({ ...position, offset: 50 }), current)).rejects.toThrow('close unknown')
    expect((await store.get(get(), current)).position).toEqual(position)
    await expect(store.set(set(), current)).resolves.toMatchObject({ position })
    expect(JSON.parse(await readFile(file, 'utf8')).records[0].position).toEqual(position)
    await expect(store.shutdown()).resolves.toBeUndefined()
  })

  it('requires owner before I/O and adopts a completed atomic publication', async () => {
    const store = new NativeReadingStore(file)
    await expect(store.get(get(), () => { throw new Error('stale') })).rejects.toThrow('stale')
    await expect(readFile(file)).rejects.toMatchObject({ code: 'ENOENT' })
    let live = true
    mocks.publish.mockImplementation(async (path, value) => {
      await actual.writeAtomicJson(path, value)
      live = false
    })
    await expect(store.set(set(), () => { if (!live) throw new Error('stale') })).resolves.toMatchObject({ position })
    // The actual rename has completed before this owner retirement.
    expect(JSON.parse(await readFile(file, 'utf8')).records[0].position).toEqual(position)
    await store.shutdown()
  })

  it('retires before rename with positive cleanup and preserves the prior source for a new owner', async () => {
    const store = new NativeReadingStore(file)
    await store.set(set(), current)
    let live = true
    mocks.publish.mockImplementationOnce(async (path, value, beforeCommit) => {
      await actual.writeAtomicJson(path, value, () => {
        live = false
        beforeCommit?.()
      })
    })
    await expect(store.set(set({ ...position, offset: 50 }), () => {
      if (!live) throw new Error('retired owner')
    })).rejects.toBeInstanceOf(actual.AtomicJsonPrecommitError)
    expect(JSON.parse(await readFile(file, 'utf8')).records[0].position).toEqual(position)
    expect((await store.get(get(), current)).position).toEqual(position)
    await store.set(set({ ...position, offset: 70 }), current)
    expect(JSON.parse(await readFile(file, 'utf8')).records[0].position.offset).toBe(70)
    await store.shutdown()
  })

  it('preserves local extensions and excludes foreign wire data when updating an anchor', async () => {
    const saved = { ...position, reference: 'legacy-user-anchor-v1', local: 2 }
    await writeFile(file, JSON.stringify({ version: 1, extension: true, records: [
      { cwd: target.cwd, sessionPath: target.sessionPath, local: 1, position: saved }
    ] }))
    const store = new NativeReadingStore(file)
    expect((await store.get(get(), current)).position).toEqual({ ...position, reference: saved.reference })
    const next = { entryId: null, offset: 0, follow: true }
    expect(await store.set(JSON.stringify({ target, position: { ...next, body: 'excluded' } }), current)).toEqual({ target, position: next })
    expect(JSON.parse(await readFile(file, 'utf8'))).toEqual({ version: 1, extension: true, records: [
      { cwd: target.cwd, sessionPath: target.sessionPath, local: 1, position: { ...next, local: 2 } }
    ] })
    await store.shutdown()
  })

  it('rejects duplicate/unsafe wire input and requires an anchor away from follow', () => {
    for (const raw of [
      '{"target":{},"target":{}}',
      JSON.stringify({ target, extra: true }),
      JSON.stringify({ target: { ...target, selectionRevision: 0 } }),
      set().replace('12.5', '1e999'),
      set().replace('12.5', '-0'),
      JSON.stringify({ target, position: { entryId: null, offset: 0, follow: false } }),
      set().replace('12.5', '12.50000000000000001')
    ]) expect(() => parseNativeReadingParams('reading.set', raw)).toThrow()
    expect(parseNativeReadingParams('reading.set', set({ ...position, offset: Number.MAX_SAFE_INTEGER })).position.offset)
      .toBe(Number.MAX_SAFE_INTEGER)
    expect(parseNativeReadingParams('reading.set', JSON.stringify({
      target, position: { entryId: null, offset: 0, follow: true }
    })).position).toEqual({ entryId: null, offset: 0, follow: true })
  })
})
