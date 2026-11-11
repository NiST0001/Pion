import { mkdir, mkdtemp, open, readFile, rename, rm, unlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { assertThemeSettingsOwner, ThemeSettingsStore } from '../../src/main/theme-settings'

vi.mock('electron', () => { throw new Error('theme settings must not load Electron at runtime') })
vi.mock('node:fs/promises', async (importOriginal) => {
  const fs = await importOriginal<typeof import('node:fs/promises')>()
  return { ...fs, open: vi.fn(fs.open), mkdir: vi.fn(fs.mkdir), rename: vi.fn(fs.rename), unlink: vi.fn(fs.unlink) }
})
const roots: string[] = []
afterEach(async () => {
  vi.restoreAllMocks()
  vi.clearAllMocks()
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: Error) => void
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail })
  return { promise, resolve, reject }
}

it('starts and awaits both independent settings shutdowns during application quit', async () => {
  const source = await readFile(join(process.cwd(), 'src/main/index.ts'), 'utf8')
  expect(source).toContain('const stores = await Promise.allSettled(profileServicesStarted ? [')
  expect(source).toContain('themeSettings.shutdown(), questionSettings.shutdown()')
  expect(source).toContain('[...producers, ...stores]')
  expect(source).toContain("throw new AggregateError(failures, '宿主关闭收口状态未核验')")
})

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
  expect(await store.get()).toBe('plain-light')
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
  expect(await readFile(path, 'utf8')).toBe('{broken')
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
  const restored = new ThemeSettingsStore(() => path)
  expect(await restored.get()).toBe('division-dark')
  expect(() => restored.set('division-unknown')).toThrow('主题参数无效')
  expect(JSON.parse(await readFile(path, 'utf8'))).toBe('division-dark')
  await writeFile(path, JSON.stringify('division-unknown'))
  await expect(new ThemeSettingsStore(() => path).get()).rejects.toThrow('主题配置无效')
})

it('waits for late read close after timeout and shares shutdown', async () => {
  const controller = new AbortController()
  vi.spyOn(AbortSignal, 'timeout').mockReturnValue(controller.signal)
  const closing = deferred<void>()
  const started = deferred<void>()
  vi.mocked(open).mockResolvedValueOnce({
    readFile: async () => '"plain-dark"',
    close: () => { started.resolve(); return closing.promise }
  } as unknown as Awaited<ReturnType<typeof open>>)
  const store = new ThemeSettingsStore(() => '/fixture/theme.json')
  const reading = store.get()
  await started.promise
  controller.abort()
  await expect(reading).rejects.toMatchObject({ name: 'AbortError', code: 'ABORT_ERR' })
  await expect(store.set('plain-light')).rejects.toThrow('尚未收口')
  const shutdown = store.shutdown()
  expect(store.shutdown()).toBe(shutdown)
  let settled = false
  void shutdown.then(() => { settled = true })
  await Promise.resolve()
  expect(settled).toBe(false)
  await expect(store.get()).rejects.toThrow('正在关闭')
  closing.resolve()
  await expect(shutdown).resolves.toBeUndefined()
})

it('keeps a late close failure unknown and rejects shutdown', async () => {
  const controller = new AbortController()
  vi.spyOn(AbortSignal, 'timeout').mockReturnValue(controller.signal)
  const closing = deferred<void>()
  const started = deferred<void>()
  vi.mocked(open).mockResolvedValueOnce({
    readFile: async () => '"plain-dark"',
    close: () => { started.resolve(); return closing.promise }
  } as unknown as Awaited<ReturnType<typeof open>>)
  const store = new ThemeSettingsStore(() => '/fixture/theme.json')
  const reading = store.get()
  await started.promise
  const shutdown = store.shutdown()
  controller.abort()
  await expect(reading).rejects.toMatchObject({ name: 'AbortError' })
  closing.reject(new Error('close failed'))
  await expect(shutdown).rejects.toThrow('收口状态未知')
  expect(store.shutdown()).toBe(shutdown)
  await expect(store.get()).rejects.toThrow('正在关闭')
  await expect(store.set('plain-light')).rejects.toThrow('正在关闭')
})

it('isolates an uncertain rename and preserves the recoverable staging path', async () => {
  vi.mocked(mkdir).mockResolvedValueOnce(undefined)
  vi.mocked(open).mockResolvedValueOnce({
    writeFile: async () => undefined,
    close: async () => undefined
  } as unknown as Awaited<ReturnType<typeof open>>)
  const renameFailure = new Error('rename failed')
  vi.mocked(rename).mockRejectedValueOnce(renameFailure)
  const store = new ThemeSettingsStore(() => '/fixture/theme.json')
  const failure = await store.set('plain-dark').then(() => { throw new Error('expected failure') }, (error: unknown) => error as Error)
  const temporary = vi.mocked(open).mock.calls.at(-1)?.[0]
  expect(failure).toMatchObject({ cause: renameFailure })
  expect(failure.message).toContain(temporary)
  expect(vi.mocked(open).mock.calls.at(-1)?.slice(1)).toEqual(['wx', 0o600])
  expect(unlink).not.toHaveBeenCalled()
  await expect(store.set('plain-light')).rejects.toThrow('状态未知')
  await expect(store.shutdown()).rejects.toThrow('收口状态未知')
})

it('preserves the staging path when cleanup after a write failure is unknown', async () => {
  vi.mocked(mkdir).mockResolvedValueOnce(undefined)
  vi.mocked(open).mockResolvedValueOnce({
    writeFile: async () => { throw new Error('write failed') },
    close: async () => undefined
  } as unknown as Awaited<ReturnType<typeof open>>)
  const cleanupFailure = new Error('cleanup failed')
  vi.mocked(unlink).mockRejectedValueOnce(cleanupFailure)
  const store = new ThemeSettingsStore(() => '/fixture/theme.json')
  const failure = await store.set('plain-dark').then(() => { throw new Error('expected failure') }, (error: unknown) => error as Error)
  expect(failure).toMatchObject({ cause: cleanupFailure })
  expect(failure.message).toContain(vi.mocked(open).mock.calls.at(-1)?.[0])
  expect(rename).not.toHaveBeenCalled()
  await expect(store.shutdown()).rejects.toThrow('收口状态未知')
})

it('holds an admitted write behind an earlier timed-out read until actual close and rejects on unknown close', async () => {
  const controller = new AbortController()
  vi.spyOn(AbortSignal, 'timeout').mockReturnValue(controller.signal)
  const closing = deferred<void>()
  const started = deferred<void>()
  vi.mocked(open).mockResolvedValueOnce({
    readFile: async () => '"plain-dark"',
    close: () => { started.resolve(); return closing.promise }
  } as unknown as Awaited<ReturnType<typeof open>>)
  const store = new ThemeSettingsStore(() => '/fixture/theme.json')
  const reading = store.get()
  await started.promise
  const writing = store.set('plain-light')
  const laterRead = store.get()
  controller.abort()
  await expect(reading).rejects.toMatchObject({ name: 'AbortError' })
  expect(rename).not.toHaveBeenCalled()
  closing.reject(new Error('close failed'))
  await expect(writing).rejects.toThrow('状态未知')
  await expect(laterRead).rejects.toThrow('状态未知')
  expect(rename).not.toHaveBeenCalled()
  await expect(store.shutdown()).rejects.toThrow('收口状态未知')
})

it('commits an admitted write only after a timed-out earlier read closes successfully', async () => {
  const controller = new AbortController()
  vi.spyOn(AbortSignal, 'timeout').mockReturnValue(controller.signal)
  const closing = deferred<void>()
  const started = deferred<void>()
  vi.mocked(open).mockResolvedValueOnce({
    readFile: async () => '"plain-dark"',
    close: () => { started.resolve(); return closing.promise }
  } as unknown as Awaited<ReturnType<typeof open>>)
  vi.mocked(open).mockResolvedValueOnce({ writeFile: async () => undefined, close: async () => undefined } as unknown as Awaited<ReturnType<typeof open>>)
  vi.mocked(mkdir).mockResolvedValueOnce(undefined)
  vi.mocked(rename).mockResolvedValueOnce(undefined)
  const store = new ThemeSettingsStore(() => '/fixture/theme.json')
  const reading = store.get()
  await started.promise
  const writing = store.set('plain-light')
  controller.abort()
  await expect(reading).rejects.toMatchObject({ name: 'AbortError' })
  expect(rename).not.toHaveBeenCalled()
  closing.resolve()
  await expect(writing).resolves.toBe('plain-light')
  expect(rename).toHaveBeenCalledOnce()
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it('retires a timeout receipt even when abort interleaves with read settlement', async () => {
  const controller = new AbortController()
  vi.spyOn(AbortSignal, 'timeout').mockReturnValueOnce(controller.signal).mockReturnValue(new AbortController().signal)
  vi.mocked(open).mockResolvedValueOnce({
    readFile: async () => '"plain-dark"',
    close: async () => { queueMicrotask(() => controller.abort()) }
  } as unknown as Awaited<ReturnType<typeof open>>)
  const store = new ThemeSettingsStore(() => '/fixture/theme.json')
  await expect(store.get()).rejects.toMatchObject({ name: 'AbortError' })
  // Shutdown observes actual completion; a fresh store operation also observes receipt retirement.
  await Promise.resolve()
  vi.mocked(open).mockRejectedValueOnce(Object.assign(new Error('missing'), { code: 'ENOENT' }))
  await expect(store.get()).resolves.toBeNull()
  await expect(store.shutdown()).resolves.toBeUndefined()
})

it('registers reads and writes before a path provider synchronously starts shutdown', async () => {
  const closing = deferred<void>()
  const started = deferred<void>()
  vi.mocked(open).mockResolvedValueOnce({
    readFile: async () => '"plain-dark"',
    close: () => { started.resolve(); return closing.promise }
  } as unknown as Awaited<ReturnType<typeof open>>)
  let readShutdown!: Promise<void>
  const reader = new ThemeSettingsStore(() => { readShutdown = reader.shutdown(); return '/fixture/theme.json' })
  const reading = reader.get()
  await started.promise
  let readShutdownSettled = false
  void readShutdown.then(() => { readShutdownSettled = true })
  await Promise.resolve()
  expect(readShutdownSettled).toBe(false)
  closing.resolve()
  await expect(reading).resolves.toBe('plain-dark')
  await expect(readShutdown).resolves.toBeUndefined()

  const publishing = deferred<void>()
  const publishStarted = deferred<void>()
  vi.mocked(mkdir).mockResolvedValueOnce(undefined)
  vi.mocked(open).mockResolvedValueOnce({ writeFile: async () => undefined, close: async () => undefined } as unknown as Awaited<ReturnType<typeof open>>)
  vi.mocked(rename).mockImplementationOnce(() => { publishStarted.resolve(); return publishing.promise })
  let writeShutdown!: Promise<void>
  const writer = new ThemeSettingsStore(() => { writeShutdown = writer.shutdown(); return '/fixture/theme.json' })
  const writing = writer.set('plain-light')
  await publishStarted.promise
  let writeShutdownSettled = false
  void writeShutdown.then(() => { writeShutdownSettled = true })
  await Promise.resolve()
  expect(writeShutdownSettled).toBe(false)
  publishing.resolve()
  await expect(writing).resolves.toBe('plain-light')
  await expect(writeShutdown).resolves.toBeUndefined()
})

it('limits installer sync deletion to generated directories, not the application root', async () => {
  // Source contract only; do not run installation from a unit test.
  const script = await readFile('scripts/install-local.sh', 'utf8')
  expect(script).toContain('rsync -a --delete out/ "$APP_DIR/out/"')
  expect(script).toContain('rsync -a --delete node_modules/ "$APP_DIR/node_modules/"')
  expect(script).not.toMatch(/rsync[^\n]*--delete[^\n]*"\$APP_DIR\/"/)
})
