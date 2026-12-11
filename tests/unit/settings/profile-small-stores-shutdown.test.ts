import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const io = vi.hoisted(() => ({ open: vi.fn(), readFile: vi.fn(), mkdir: vi.fn(), rename: vi.fn(), unlink: vi.fn() }))
vi.mock('node:fs/promises', () => io)
import { CapabilitySettingsStore } from '../../../src/main/capability-settings'
import { ProviderVisibilityStore } from '../../../src/main/provider-visibility'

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
  await expect(store.read()).rejects.toThrow('closed')
  await expect(store.write(2)).rejects.toThrow('closed')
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

it('blocks provider writes after a bad read and explicitly reloads repaired source', async () => {
  const store = new ProviderVisibilityStore('/profile/providers.json')
  const invalid = reader({ invalid: true })
  const repaired = reader({ version: 1, disabledProviderIds: ['example'] })
  io.open.mockResolvedValueOnce(invalid).mockResolvedValueOnce(repaired)
  await expect(store.load()).rejects.toThrow()
  await expect(store.setEnabled('example', false)).rejects.toThrow()
  expect(io.open).toHaveBeenCalledTimes(1)
  await store.load()
  expect(store.disabledProviderIds).toEqual(['example'])
  expect(io.open).toHaveBeenCalledTimes(2)
  expect(invalid.close).toHaveBeenCalledTimes(1)
  expect(repaired.close).toHaveBeenCalledTimes(1)
  expect(io.rename).not.toHaveBeenCalled()
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it('allows an explicit provider reload after a settled ordinary read-close failure', async () => {
  const store = new ProviderVisibilityStore('/profile/providers.json')
  const handle = reader({ version: 1, disabledProviderIds: [] })
  handle.close.mockRejectedValue(new Error('close failed'))
  io.open.mockResolvedValueOnce(handle).mockResolvedValueOnce(reader({ version: 1, disabledProviderIds: ['example'] }))
  await expect(store.load()).rejects.toThrow('close failed')
  expect(store.getRevision()).toBe(0)
  await store.load()
  expect(store.disabledProviderIds).toEqual(['example'])
  expect(handle.close).toHaveBeenCalledTimes(1)
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it('allows capability explicit reread after an ordinary settled read-close failure', async () => {
  const store = new CapabilitySettingsStore('/profile/capabilities.json')
  const input = setup('capability').input
  const handle = reader(input)
  const failure = new Error('ordinary close failure')
  handle.close.mockRejectedValue(failure)
  io.open.mockResolvedValueOnce(handle).mockResolvedValueOnce(reader(input))
  await expect(store.get()).rejects.toMatchObject({ cause: failure })
  expect(store.getSnapshot()).toBeUndefined()
  await expect(store.get()).resolves.toMatchObject({ revision: 0 })
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it('keeps a postpublish retired capability snapshot unknown until explicit reread', async () => {
  const fs = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
  const directory = await fs.mkdtemp(join(tmpdir(), 'pion-capability-publish-'))
  const path = join(directory, 'capabilities.json')
  io.mkdir.mockImplementation(fs.mkdir)
  io.open.mockImplementation(fs.open)
  io.unlink.mockImplementation(fs.unlink)
  let retired = false
  io.rename.mockImplementation(async (source, target) => { await fs.rename(source, target); retired = true })
  const store = new CapabilitySettingsStore(path)
  const listener = vi.fn()
  store.onChanged(listener)
  try {
    await store.get()
    await expect(store.update(0, { type: 'preset', preset: 'standard' }, [], () => {
      if (retired) throw new Error('retired owner')
    })).rejects.toThrow('所属窗口已变更')
    const disk = JSON.parse(await fs.readFile(path, 'utf8'))
    expect(disk).toMatchObject({ revision: 1, defaults: { tool: true } })
    expect(store.getSnapshot()).toBeUndefined()
    expect(listener).not.toHaveBeenCalled()
    await expect(store.get()).resolves.toEqual(disk)
    expect(store.getSnapshot()).toEqual(disk)
    expect(listener).not.toHaveBeenCalled()
    await expect(store.update(0, { type: 'preset', preset: 'minimal' }, [])).rejects.toThrow('已变更')
    await expect(store.update(1, { type: 'preset', preset: 'minimal' }, [], () => {
      if (retired) throw new Error('retired owner')
    })).rejects.toThrow('retired owner')
    expect(io.rename).toHaveBeenCalledTimes(1)
    await expect(store.shutdown()).resolves.toBeUndefined()
  } finally { await fs.rm(directory, { recursive: true, force: true }) }
})

it('queues an explicit provider reread behind the failed read’s real close', async () => {
  const store = new ProviderVisibilityStore('/profile/providers.json')
  const handle = reader({ invalid: true })
  const gate = deferred()
  const entered = deferred()
  handle.close.mockImplementation(() => { entered.resolve(); return gate.promise })
  const repaired = reader({ version: 1, disabledProviderIds: ['example'] })
  io.open.mockResolvedValueOnce(handle).mockResolvedValueOnce(repaired)
  const loading = store.load()
  const failed = expect(loading).rejects.toThrow()
  const rereading = store.load()
  await entered.promise
  expect(io.open).toHaveBeenCalledTimes(1)
  const shutdown = store.shutdown()
  let done = false
  void shutdown.then(() => { done = true })
  await Promise.resolve()
  expect(done).toBe(false)
  gate.resolve()
  await Promise.all([failed, rereading, shutdown])
  expect(store.disabledProviderIds).toEqual(['example'])
  expect(io.open).toHaveBeenCalledTimes(2)
  expect(handle.close).toHaveBeenCalledTimes(1)
  expect(repaired.close).toHaveBeenCalledTimes(1)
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

it.each(['capability'] as const)('%s releases a rejected read-close operation despite its legacy tag', async (kind) => {
  const store = setup(kind)
  const handle = reader(store.input)
  const failure = Object.assign(new Error('close failed'), { closeUnknown: true })
  handle.close.mockRejectedValue(failure)
  io.open.mockResolvedValue(handle)
  const observed = await store.read().catch((error: unknown) => error)
  expect(observed).toMatchObject({ cause: failure, closeUnknown: true })
  handle.close.mockResolvedValue(undefined)
  await expect(store.read()).resolves.toBeDefined()
  await expect(store.shutdown()).resolves.toBeUndefined()
  expect(handle.close).toHaveBeenCalledTimes(2)
  expect(io.open).toHaveBeenCalledTimes(2)
})

it('provider waits for a pending read and retries an already rejected tagged read', async () => {
  const store = setup('provider')
  const failure = Object.assign(new Error('read failed'), { closeUnknown: true })
  const pending = deferred<string>()
  io.readFile.mockReturnValueOnce(pending.promise)
  const first = store.read()
  const rejected = expect(first).rejects.toBe(failure)
  let stopped = false
  const shutdown = store.shutdown().then(() => { stopped = true })
  await Promise.resolve()
  expect(stopped).toBe(false)
  pending.reject(failure)
  await rejected
  await shutdown
  const next = setup('provider')
  io.readFile.mockRejectedValueOnce(failure).mockResolvedValue(JSON.stringify(next.input))
  await expect(next.read()).rejects.toBe(failure)
  await expect(next.read()).resolves.toBeDefined()
  await expect(next.shutdown()).resolves.toBeUndefined()
})

it.each(['capability', 'provider'] as const)('%s permits an explicit save retry after tagged close rejection', async (kind) => {
  const store = setup(kind)
  const handle = writer()
  const failure = Object.assign(new Error('close unknown'), { closeUnknown: true })
  handle.close.mockRejectedValue(failure)
  io.open.mockImplementation((_path, flags) => flags === 'r' ? Promise.reject(missing()) : Promise.resolve(handle))
  io.readFile.mockRejectedValue(missing())
  await store.read()
  const snapshot = store.snapshot()
  const observed = await store.write(0).catch((error: unknown) => error)
  if (kind === 'capability') expect(observed).toMatchObject({ cause: failure, closeUnknown: true })
  else expect(observed).toBe(failure)
  expect(store.snapshot()).toEqual(snapshot)
  expect(io.rename).not.toHaveBeenCalled()
  expect(io.unlink).not.toHaveBeenCalled()
  io.open.mockClear().mockResolvedValue(writer())
  await store.write(0)
  expect(io.open).toHaveBeenCalledOnce()
  expect(io.rename).toHaveBeenCalledOnce()
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it.each(['capability', 'provider'] as const)('%s permits explicit retry after settled ordinary close, rename and cleanup failures', async (kind) => {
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
    await store.read()
    const snapshot = store.snapshot()
    await expect(store.write(0)).rejects.toThrow()
    expect(store.snapshot()).toEqual(snapshot)
    expect(handle.close).toHaveBeenCalledTimes(1)
    expect(io.unlink).toHaveBeenCalledTimes(stage === 'close' ? 0 : 1)
    io.open.mockResolvedValue(writer())
    io.rename.mockResolvedValue(undefined)
    io.unlink.mockResolvedValue(undefined)
    await store.write(0)
    await expect(store.shutdown()).resolves.toBeUndefined()
  }
})
