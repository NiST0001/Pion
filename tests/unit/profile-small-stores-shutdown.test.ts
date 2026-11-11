import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const io = vi.hoisted(() => ({ open: vi.fn(), mkdir: vi.fn(), rename: vi.fn(), unlink: vi.fn() }))
vi.mock('node:fs/promises', () => io)
import { CapabilitySettingsStore } from '../../src/main/capability-settings'
import { ProviderVisibilityStore } from '../../src/main/provider-visibility'

function deferred<T = void>() {
  let resolve!: (value: T | PromiseLike<T>) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}
function missing() { return Object.assign(new Error('missing'), { code: 'ENOENT' }) }
function writer() {
  return { writeFile: vi.fn().mockResolvedValue(undefined), sync: vi.fn().mockResolvedValue(undefined), close: vi.fn().mockResolvedValue(undefined) }
}
function reader(content: unknown) {
  const bytes = Buffer.from(JSON.stringify(content))
  return {
    stat: vi.fn().mockResolvedValue({ isFile: () => true, size: bytes.length }),
    read: vi.fn(async (buffer: Buffer, offset: number, _length: number, position: number) => {
      if (position >= bytes.length) return { bytesRead: 0 }
      bytes.copy(buffer, offset)
      return { bytesRead: bytes.length }
    }),
    close: vi.fn().mockResolvedValue(undefined)
  }
}
function setup(kind: 'capability' | 'provider') {
  if (kind === 'capability') {
    const store = new CapabilitySettingsStore('/profile/capabilities.json')
    return {
      read: () => store.get(), write: (revision: number) => store.update(revision, { type: 'preset', preset: 'standard' }, []),
      shutdown: () => store.shutdown(), snapshot: () => store.getSnapshot(),
      input: { version: 1, revision: 0, defaults: { tool: 'inherit', mcp: 'inherit', skill: 'inherit', extension: 'inherit' }, overrides: {} }
    }
  }
  const store = new ProviderVisibilityStore('/profile/providers.json')
  return {
    read: () => store.projectProviders([{ id: 'example' }]),
    write: (revision: number) => store.setEnabled('example', revision !== 0),
    shutdown: () => store.shutdown(), snapshot: () => store.disabledProviderIds,
    input: { version: 1, disabledProviderIds: [] }
  }
}

beforeEach(() => {
  io.mkdir.mockResolvedValue(undefined)
  io.rename.mockResolvedValue(undefined)
  io.unlink.mockResolvedValue(undefined)
})
afterEach(() => { vi.resetAllMocks() })

it.each(['capability', 'provider'] as const)('%s shutdown waits for admitted read close and queued writes', async (kind) => {
  const store = setup(kind)
  const handle = reader(store.input)
  const close = deferred()
  const entered = deferred()
  handle.close.mockImplementation(() => { entered.resolve(); return close.promise })
  const writes = [writer(), writer()]
  io.open.mockImplementation((_path, flags) => flags === 'r' ? Promise.resolve(handle) : Promise.resolve(writes.shift()))
  const read = store.read()
  const first = store.write(0)
  const second = store.write(1)
  await entered.promise
  const shutdown = store.shutdown()
  expect(store.shutdown()).toBe(shutdown)
  let done = false
  void shutdown.then(() => { done = true })
  await expect(store.read()).rejects.toThrow('关闭')
  await expect(store.write(2)).rejects.toThrow('关闭')
  expect(done).toBe(false)
  close.resolve()
  await Promise.all([read, first, second, shutdown])
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(io.rename).toHaveBeenCalledTimes(2)
  expect(done).toBe(true)
  expect(store.snapshot()).toBeDefined()
})

it.each(['capability', 'provider'] as const)('%s shutdown waits for the temporary file close', async (kind) => {
  const store = setup(kind)
  const handle = writer()
  const gate = deferred()
  const entered = deferred()
  handle.close.mockImplementation(() => { entered.resolve(); return gate.promise })
  io.open.mockImplementation((_path, flags) => flags === 'r' ? Promise.reject(missing()) : Promise.resolve(handle))
  const saving = store.write(0)
  await entered.promise
  const shutdown = store.shutdown()
  let done = false
  void shutdown.then(() => { done = true })
  await Promise.resolve()
  expect(done).toBe(false)
  expect(io.rename).not.toHaveBeenCalled()
  gate.resolve()
  await Promise.all([saving, shutdown])
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(io.rename).toHaveBeenCalledTimes(1)
})

it.each(['capability', 'provider'] as const)('%s shutdown waits for an admitted rename', async (kind) => {
  const store = setup(kind)
  const gate = deferred()
  const entered = deferred()
  io.open.mockImplementation((_path, flags) => flags === 'r' ? Promise.reject(missing()) : Promise.resolve(writer()))
  io.rename.mockImplementation(() => { entered.resolve(); return gate.promise })
  const saving = store.write(0)
  await entered.promise
  const shutdown = store.shutdown()
  let done = false
  void shutdown.then(() => { done = true })
  await Promise.resolve()
  expect(done).toBe(false)
  gate.resolve()
  await Promise.all([saving, shutdown])
  expect(done).toBe(true)
})

it('keeps the provider failed-read promise for later loads', async () => {
  const store = new ProviderVisibilityStore('/profile/providers.json')
  io.open.mockResolvedValue(reader({ invalid: true }))
  const loading = store.load()
  await expect(loading).rejects.toThrow()
  expect(store.load()).toBe(loading)
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it('retains the failed provider load promise when read close is unknown', async () => {
  const store = new ProviderVisibilityStore('/profile/providers.json')
  const handle = reader({ version: 1, disabledProviderIds: [] })
  handle.close.mockRejectedValue(new Error('close failed'))
  io.open.mockResolvedValue(handle)
  const loading = store.load()
  await expect(loading).rejects.toThrow()
  expect(store.load()).toBe(loading)
  await expect(store.shutdown()).rejects.toThrow('未知')
})

it('shares provider load identity through a failed read and waits for its real close', async () => {
  const store = new ProviderVisibilityStore('/profile/providers.json')
  const handle = reader({ invalid: true })
  const gate = deferred()
  const entered = deferred()
  handle.close.mockImplementation(() => { entered.resolve(); return gate.promise })
  io.open.mockResolvedValue(handle)
  const loading = store.load()
  const failed = expect(loading).rejects.toThrow()
  expect(store.load()).toBe(loading)
  await entered.promise
  const shutdown = store.shutdown()
  let done = false
  void shutdown.then(() => { done = true })
  await Promise.resolve()
  expect(done).toBe(false)
  gate.resolve()
  await failed
  await shutdown
  expect(io.open).toHaveBeenCalledTimes(1)
  expect(handle.close).toHaveBeenCalledTimes(1)
})

it.each(['capability', 'provider'] as const)('%s retries failed writes after confirmed close and cleanup', async (kind) => {
  for (const stage of ['writeFile', 'sync'] as const) {
    vi.clearAllMocks()
    io.mkdir.mockResolvedValue(undefined)
    io.rename.mockResolvedValue(undefined)
    io.unlink.mockResolvedValue(undefined)
    const store = setup(kind)
    const first = writer()
    const failed = writer()
    const retry = writer()
    failed[stage].mockRejectedValue(new Error(stage))
    const handles = [first, failed, retry]
    io.open.mockImplementation((_path, flags) => flags === 'r' ? Promise.reject(missing()) : Promise.resolve(handles.shift()))
    await store.write(0)
    const snapshot = store.snapshot()
    await expect(store.write(1)).rejects.toThrow()
    expect(store.snapshot()).toEqual(snapshot)
    expect(failed.close).toHaveBeenCalledTimes(1)
    expect(io.unlink).toHaveBeenCalledTimes(1)
    expect(io.rename).toHaveBeenCalledTimes(1)
    await store.write(1)
    expect(io.rename).toHaveBeenCalledTimes(2)
    await expect(store.shutdown()).resolves.toBeUndefined()
  }
})

it.each(['capability', 'provider'] as const)('%s shutdown waits for failed-write cleanup', async (kind) => {
  const store = setup(kind)
  const handle = writer()
  handle.writeFile.mockRejectedValue(new Error('write failed'))
  const gate = deferred()
  const entered = deferred()
  io.open.mockImplementation((_path, flags) => flags === 'r' ? Promise.reject(missing()) : Promise.resolve(handle))
  io.unlink.mockImplementation(() => { entered.resolve(); return gate.promise })
  const saving = store.write(0)
  const failed = expect(saving).rejects.toThrow()
  await entered.promise
  const shutdown = store.shutdown()
  let done = false
  void shutdown.then(() => { done = true })
  await Promise.resolve()
  expect(done).toBe(false)
  gate.resolve()
  await failed
  await shutdown
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(io.rename).not.toHaveBeenCalled()
})

it.each(['capability', 'provider'] as const)('%s retains an invalid source without saving', async (kind) => {
  const store = setup(kind)
  const handle = reader({ invalid: true })
  io.open.mockResolvedValue(handle)
  await expect(store.read()).rejects.toThrow()
  await expect(store.write(0)).rejects.toThrow()
  await expect(store.shutdown()).resolves.toBeUndefined()
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(io.open).toHaveBeenCalledTimes(1)
  expect(io.rename).not.toHaveBeenCalled()
})

it.each(['capability', 'provider'] as const)('%s isolates unknown read close', async (kind) => {
  const store = setup(kind)
  const handle = reader(store.input)
  handle.close.mockRejectedValue(new Error('close failed'))
  io.open.mockResolvedValue(handle)
  await expect(store.read()).rejects.toThrow()
  await expect(store.write(0)).rejects.toThrow()
  await expect(store.shutdown()).rejects.toThrow('未知')
  expect(io.open).toHaveBeenCalledTimes(1)
})

it.each(['capability', 'provider'] as const)('%s isolates unknown save close, rename, and cleanup', async (kind) => {
  for (const stage of ['close', 'rename', 'cleanup'] as const) {
    vi.clearAllMocks()
    const store = setup(kind)
    const handle = writer()
    io.open.mockImplementation((_path, flags) => flags === 'r' ? Promise.reject(missing()) : Promise.resolve(handle))
    io.mkdir.mockResolvedValue(undefined)
    io.rename.mockResolvedValue(undefined)
    io.unlink.mockResolvedValue(undefined)
    if (stage === 'close') handle.close.mockRejectedValue(new Error('close'))
    if (stage === 'rename') io.rename.mockRejectedValue(new Error('rename'))
    if (stage === 'cleanup') {
      handle.writeFile.mockRejectedValue(new Error('write'))
      io.unlink.mockRejectedValue(new Error('unlink'))
    }
    await expect(store.write(0)).rejects.toThrow()
    await expect(store.write(0)).rejects.toThrow('未知')
    await expect(store.shutdown()).rejects.toThrow('未知')
    expect(handle.close).toHaveBeenCalledTimes(1)
    if (stage !== 'cleanup') expect(io.unlink).not.toHaveBeenCalled()
  }
})
