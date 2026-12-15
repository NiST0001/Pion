import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { deferred } from '../support/deferred'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'
import { ProviderVisibilityStore } from '../../../src/main/provider-visibility'

const mocks = vi.hoisted(() => ({
  read: vi.fn<typeof import('node:fs/promises').readFile>(),
  open: vi.fn<typeof import('node:fs/promises').open>(),
  rename: vi.fn<typeof import('node:fs/promises').rename>()
}))
vi.mock('node:fs/promises', async (importOriginal) => ({
  ...await importOriginal<typeof import('node:fs/promises')>(), readFile: mocks.read, open: mocks.open, rename: mocks.rename
}))
let fs: typeof import('node:fs/promises')
let root: string
let path: string
const source = JSON.stringify({ version: 1, disabledProviderIds: [] })
beforeAll(async () => { fs = await vi.importActual<typeof fs>('node:fs/promises') })
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'pion-provider-guard-'))
  path = join(root, 'visibility.json')
  await writeFile(path, source)
  mocks.read.mockReset().mockImplementation(fs.readFile)
  mocks.open.mockReset().mockImplementation(fs.open)
  mocks.rename.mockReset().mockImplementation(fs.rename)
})
afterEach(async () => { await rm(root, { recursive: true, force: true }) })

it.each(['load', 'queued'] as const)('refuses a retired owner after %s without staging or replacing the source', async (phase) => {
  const entered = deferred()
  const blocked = deferred()
  let current = true
  mocks.read.mockImplementationOnce(async (...args) => {
    entered.resolve()
    await blocked.promise
    return fs.readFile(...args)
  })
  const store = new ProviderVisibilityStore(path)
  const preceding = phase === 'queued' ? store.setEnabled('openai', true) : undefined
  const saving = store.setEnabled('anthropic', false, () => { if (!current) throw new Error('retired owner') })
  const rejected = expect(saving).rejects.toThrow('retired owner')
  await entered.promise
  current = false
  blocked.resolve()
  await preceding
  await rejected
  expect(mocks.open).not.toHaveBeenCalled()
  expect(await readFile(path, 'utf8')).toBe(source)
  expect(store.disabledProviderIds).toEqual([])
  expect(mocks.rename).not.toHaveBeenCalled()
  expect(await readdir(root)).toEqual(['visibility.json'])
  await store.shutdown()
})

it('cleans a closed staging file on precommit retirement and permits an explicit later save', async () => {
  const store = new ProviderVisibilityStore(path)
  await store.load()
  let current = true
  mocks.open.mockImplementationOnce(async (...args) => {
    const handle = await fs.open(...args)
    return new Proxy(handle, {
      get(target, key) {
        if (key === 'close') return async () => { await target.close(); current = false }
        const value = Reflect.get(target, key, target)
        return typeof value === 'function' ? value.bind(target) : value
      }
    })
  })
  const revision = store.getRevision()
  await expect(store.setEnabled('openai', false, () => { if (!current) throw new Error('retired owner') })).rejects.toMatchObject({
    message: 'JSON publication retired before commit', cause: new Error('retired owner')
  })
  expect(await readFile(path, 'utf8')).toBe(source)
  expect(store.disabledProviderIds).toEqual([])
  expect(store.getRevision()).toBe(revision)
  expect(mocks.rename).not.toHaveBeenCalled()
  expect(await readdir(root)).toEqual(['visibility.json'])
  await store.setEnabled('anthropic', false)
  expect(store.disabledProviderIds).toEqual(['anthropic'])
  await store.shutdown()
})

it('reports a committed save when the UI retires after rename', async () => {
  const store = new ProviderVisibilityStore(path)
  await store.load()
  const revision = store.getRevision()
  let current = true
  mocks.rename.mockImplementationOnce(async (...args) => { await fs.rename(...args); current = false })
  await expect(store.setEnabled('openai', false, () => { if (!current) throw new Error('retired owner') })).resolves.toBeUndefined()
  expect(current).toBe(false)
  expect(store.disabledProviderIds).toEqual(['openai'])
  expect(store.getRevision()).toBe(revision + 1)
  expect(JSON.parse(await readFile(path, 'utf8'))).toEqual({ version: 1, disabledProviderIds: ['openai'] })
  await store.shutdown()
})
