import { mkdtemp, open, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { assertThemeSettingsOwner, ThemeSettingsStore } from '../../../src/main/theme-settings'

vi.mock('electron', () => { throw new Error('theme settings must not load Electron at runtime') })
vi.mock('node:fs/promises', async (importOriginal) => {
  const fs = await importOriginal<typeof import('node:fs/promises')>()
  return { ...fs, readFile: vi.fn(fs.readFile), open: vi.fn(fs.open) }
})
const roots: string[] = []
afterEach(async () => {
  vi.restoreAllMocks()
  vi.clearAllMocks()
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}

it('restricts theme access to the owning main frame', () => {
  const frame = {}
  const event = { sender: { id: 10, mainFrame: frame }, senderFrame: frame } as unknown as Electron.IpcMainInvokeEvent
  expect(() => assertThemeSettingsOwner(event, 10)).not.toThrow()
  expect(() => assertThemeSettingsOwner(event, 11)).toThrow()
  expect(() => assertThemeSettingsOwner(event, undefined)).toThrow()
  expect(() => assertThemeSettingsOwner({ ...event, senderFrame: {} as Electron.WebFrameMain }, 10)).toThrow()
})

it('uses the injected path lazily and propagates path errors without a fallback', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-theme-path-'))
  roots.push(root)
  const path = join(root, 'nested', 'theme.json')
  const pathError = new Error('path unavailable')
  const resolvePath = vi.fn(() => path)
  const store = new ThemeSettingsStore(resolvePath)
  expect(resolvePath).not.toHaveBeenCalled()
  expect(await store.get()).toBeNull()
  await store.set('plain-dark')
  expect(await readFile(path, 'utf8')).toBe('"plain-dark"\n')
  expect(resolvePath).toHaveBeenCalledTimes(2)
  resolvePath.mockImplementation(() => { throw pathError })
  await expect(store.get()).rejects.toBe(pathError)
  await expect(store.set('plain-light')).rejects.toBe(pathError)
  const missingPathError = Object.assign(new Error('path provider failed'), { code: 'ENOENT' })
  resolvePath.mockImplementation(() => { throw missingPathError })
  await expect(store.get()).rejects.toBe(missingPathError)
  expect(await readFile(path, 'utf8')).toBe('"plain-dark"\n')
  resolvePath.mockReturnValue(path)
  expect(await store.get()).toBe('plain-dark')
  await expect(store.set('plain-light')).resolves.toBe('plain-light')
})

it('restores the last theme in a new store and rejects invalid values without overwriting', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-theme-'))
  roots.push(root)
  const path = join(root, 'pion-theme.json')
  const store = new ThemeSettingsStore(() => path)
  expect(await store.get()).toBeNull()
  await Promise.all([store.set('plain-dark'), store.set('plain-light')])
  expect(await new ThemeSettingsStore(() => path).get()).toBe('plain-light')
  for (const invalid of [null, {}, 'unknown', true]) expect(() => store.set(invalid)).toThrow()
  expect(JSON.parse(await readFile(path, 'utf8'))).toBe('plain-light')
  await writeFile(path, '{broken')
  await expect(store.get()).rejects.toThrow()
  await expect(store.set('terracotta-light')).rejects.toThrow()
  expect(await readFile(path, 'utf8')).toBe('{broken')
  await writeFile(path, JSON.stringify('plain-light'))
  expect(await store.get()).toBe('plain-light')
  await store.set('terracotta-light')
  expect(await store.get()).toBe('terracotta-light')
})

it('persists division-dark across store instances without allowing unknown IDs to replace it', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-theme-division-'))
  roots.push(root)
  const path = join(root, 'pion-theme.json')
  const store = new ThemeSettingsStore(() => path)
  await store.set('terracotta-dark')
  await expect(store.set('division-dark')).resolves.toBe('division-dark')
  expect(await new ThemeSettingsStore(() => path).get()).toBe('division-dark')
  expect(() => store.set('division-unknown')).toThrow('主题参数无效')
  expect(JSON.parse(await readFile(path, 'utf8'))).toBe('division-dark')
  await writeFile(path, JSON.stringify('division-unknown'))
  await expect(new ThemeSettingsStore(() => path).get()).rejects.toThrow('主题配置无效')
})

it('rechecks the owner before publication and drains accepted reads and saves on shutdown', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-theme-owner-'))
  roots.push(root)
  const path = join(root, 'pion-theme.json')
  const store = new ThemeSettingsStore(() => path)
  await store.set('plain-dark')
  let checks = 0
  await expect(store.set('plain-light', () => {
    if (++checks > 1) throw new Error('retired owner')
  })).rejects.toMatchObject({ cause: { message: 'retired owner' } })
  expect(await store.get()).toBe('plain-dark')
  const prior = store.get()
  const saving = store.set('division-dark')
  const latest = store.get()
  const shutdown = store.shutdown()
  await expect(store.get()).rejects.toThrow('closed')
  await expect(store.set('plain-light')).rejects.toThrow('closed')
  expect(await prior).toBe('plain-dark')
  expect(await saving).toBe('division-dark')
  expect(await latest).toBe('division-dark')
  await shutdown
})

it('keeps an actual pending read in the shutdown drain', async () => {
  const reading = deferred<string>()
  const started = deferred<void>()
  vi.mocked(readFile).mockImplementationOnce(() => { started.resolve(); return reading.promise })
  const store = new ThemeSettingsStore(() => '/fixture/theme.json')
  const result = store.get()
  await started.promise
  let drained = false
  const shutdown = store.shutdown().then(() => { drained = true })
  await Promise.resolve()
  expect(drained).toBe(false)
  await expect(store.get()).rejects.toThrow('closed')
  reading.resolve('"plain-dark"')
  await expect(result).resolves.toBe('plain-dark')
  await shutdown
})

it('permits an explicit save after a settled staging close failure', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-theme-close-'))
  roots.push(root)
  const path = join(root, 'pion-theme.json')
  const store = new ThemeSettingsStore(() => path)
  await store.set('plain-dark')
  const fs = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
  vi.mocked(open).mockImplementationOnce(async (...args) => {
    const handle = await fs.open(...args)
    return new Proxy(handle, { get(target, property) {
      if (property === 'close') return async () => { await target.close(); throw new Error('close failed') }
      const value = Reflect.get(target, property, target)
      return typeof value === 'function' ? value.bind(target) : value
    } })
  })
  await expect(store.set('plain-light')).rejects.toThrow('close failed')
  expect(await store.get()).toBe('plain-dark')
  await expect(store.set('division-dark')).resolves.toBe('division-dark')
  await store.shutdown()
  expect(await new ThemeSettingsStore(() => path).get()).toBe('division-dark')
})
