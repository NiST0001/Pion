import { EventEmitter } from 'node:events'
import { resolve, win32 } from 'node:path'
import type { SettingsManager } from '@earendil-works/pi-coding-agent'
import { afterEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  execFile: vi.fn(),
  install: vi.fn(),
  remove: vi.fn(),
  getAgentDir: vi.fn()
}))
vi.mock('node:child_process', () => ({ execFile: mocks.execFile }))
vi.mock('../../../src/main/pi-runtime', () => ({ piCliPath: () => '/fixture/cli.js' }))
vi.mock('@earendil-works/pi-coding-agent', () => ({
  getAgentDir: mocks.getAgentDir,
  SettingsManager: { create: vi.fn() },
  DefaultPackageManager: class {
    installAndPersist = mocks.install
    removeAndPersist = mocks.remove
  }
}))

import { isClosedPluginCliFailure, PluginManager } from '../../../src/main/plugin-manager'
import { createNativeP5PluginsDomain } from '../../../src/host/native/business/plugins'
import type { NativePluginResponse } from '../../../src/shared/desktop-protocol/native-p5-plugins'

function deferred<T>() {
  let resolvePromise!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((resolveValue, rejectValue) => {
    resolvePromise = resolveValue
    reject = rejectValue
  })
  return { promise, resolve: resolvePromise, reject }
}

const root = resolve('fixture-agent')
const settings = (extra: Record<string, unknown> = {}) => ({
  getPackages: () => [],
  getGlobalSettings: () => ({ packages: typeof extra.getPackages === 'function' ? extra.getPackages() : [] }),
  getNpmCommand: () => undefined,
  flush: async () => undefined,
  drainErrors: () => [],
  ...extra
} as unknown as SettingsManager)

afterEach(() => {
  vi.unstubAllGlobals()
  vi.unstubAllEnvs()
  vi.clearAllMocks()
})

describe('PluginManager lifecycle', () => {
  it('is lazy, fixes the injected root on first use, and tracks re-entrant shutdown', async () => {
    let manager!: PluginManager
    let shutdown!: Promise<void>
    let done = false
    const getRoot = vi.fn(() => root)
    const factory = vi.fn((_cwd: string, agentDir: string) => {
      expect(agentDir).toBe(root)
      return settings({ getPackages: () => {
        shutdown = manager.shutdown()
        void shutdown.then(() => { done = true })
        expect(done).toBe(false)
        return ['./plugin']
      } })
    })
    manager = new PluginManager({ getAgentDir: getRoot, createSettingsManager: factory })
    expect(getRoot).not.toHaveBeenCalled()
    const read = manager.getInstalled()
    expect(await read).toEqual([resolve(root, './plugin')])
    expect(manager.shutdown()).toBe(shutdown)
    await shutdown
    expect(done).toBe(true)
    expect(getRoot).toHaveBeenCalledOnce()
    await expect(manager.getInstalled()).rejects.toThrow('关闭')
    await expect(manager.install('npm:fixture')).rejects.toThrow('关闭')
    await expect(manager.uninstall('npm:fixture')).rejects.toThrow('关闭')
    await expect(manager.getCatalog()).rejects.toThrow('关闭')
  })

  it('aborts catalog but waits for the original response body and discards late results', async () => {
    const body = deferred<string>()
    const started = deferred<AbortSignal>()
    vi.stubGlobal('fetch', vi.fn((_url: string, options: { signal: AbortSignal }) => {
      started.resolve(options.signal)
      return Promise.resolve(new Response(new ReadableStream<Uint8Array>({
        async start(controller) {
          controller.enqueue(new TextEncoder().encode(await body.promise))
          controller.close()
        }
      })))
    }))
    const manager = new PluginManager()
    const catalog = manager.getCatalog()
    const rejected = expect(catalog).rejects.toThrow('关闭')
    const signal = await started.promise
    const shutdown = manager.shutdown()
    let done = false
    void shutdown.then(() => { done = true })
    expect(signal.aborted).toBe(true)
    await Promise.resolve()
    expect(done).toBe(false)
    body.resolve('<article data-package-card="true" data-package-name="fixture" data-package-path="/fixture"></article>')
    await rejected
    await shutdown
    expect(done).toBe(true)
  })

  it('keeps the SDK operation and settings flush through failure', async () => {
    const sdk = deferred<void>()
    const flush = deferred<void>()
    const started = deferred<void>()
    const flushing = deferred<void>()
    const failure = new Error('sdk failure token=npm_private https://private.example/repo')
    mocks.install.mockImplementation(() => { started.resolve(); return sdk.promise })
    const manager = new PluginManager({
      getAgentDir: () => root,
      findExecutable: (name) => name === 'bun' ? '/fixture/bun' : null,
      createSettingsManager: () => settings({ flush: () => { flushing.resolve(); return flush.promise } })
    })
    const install = manager.install('npm:fixture')
    const rejected = expect(install).rejects.toMatchObject({ message: '插件操作失败', cause: failure })
    await started.promise
    const shutdown = manager.shutdown()
    let done = false
    void shutdown.then(() => { done = true })
    sdk.reject(failure)
    await flushing.promise
    expect(done).toBe(false)
    flush.resolve()
    await rejected
    await shutdown
    expect(done).toBe(true)
  })

  it('shares installed reads and serializes mutation until the original SDK and flush settle', async () => {
    const sdk = deferred<void>()
    const started = deferred<void>()
    const read = vi.fn(() => ['npm:fixture'])
    mocks.install.mockImplementationOnce(() => { started.resolve(); return sdk.promise })
    const manager = new PluginManager({
      getAgentDir: () => root,
      createSettingsManager: () => settings({ getPackages: read }),
      findExecutable: name => name === 'bun' ? '/fixture/bun' : null
    })
    const first = manager.install('npm:fixture')
    await started.promise
    const second = manager.uninstall('npm:fixture')
    const installed = manager.getInstalled()
    expect(manager.getInstalled()).toBe(installed)
    expect(read).not.toHaveBeenCalled()
    expect(mocks.remove).not.toHaveBeenCalled()
    mocks.remove.mockResolvedValueOnce(true)
    sdk.resolve()
    await first
    await second
    expect(await installed).toEqual(['npm:fixture'])
    expect(read).toHaveBeenCalledOnce()
    await manager.shutdown()
  })

  it.each(['npm', 'bun', 'none'])('rejects bad settings before %s lookup, dispatch or SDK construction', async command => {
    const cause = new Error('https://private.example/repo token=npm_private')
    const findExecutable = vi.fn((name: string) => name === command ? `/fixture/${name}` : null)
    const createPackageManager = vi.fn()
    const beforeDispatch = vi.fn()
    const getNpmCommand = vi.fn()
    const manager = new PluginManager({
      getAgentDir: () => root,
      createSettingsManager: () => settings({
        getNpmCommand,
        drainErrors: () => [{ scope: 'global', path: '/private/settings.json', error: cause }]
      }),
      createPackageManager,
      findExecutable,
      nodeExecutable: () => process.execPath
    })
    await expect(manager.install('npm:fixture', beforeDispatch)).rejects.toMatchObject({
      message: '插件用户级配置读取失败', cause
    })
    expect(beforeDispatch.mock.calls).toEqual([['admit']])
    expect(getNpmCommand).not.toHaveBeenCalled()
    expect(findExecutable).not.toHaveBeenCalled()
    expect(createPackageManager).not.toHaveBeenCalled()
    expect(mocks.execFile).not.toHaveBeenCalled()
    await manager.shutdown()
  })

  it('keeps captured home and agent roots distinct while fixing the CLI Node on its first use', async () => {
    const home = resolve('fixture-home')
    const getHome = vi.fn(() => home)
    const getRoot = vi.fn(() => root)
    const getNode = vi.fn(() => process.execPath)
    const createSettingsManager = vi.fn(() => settings())
    mocks.execFile.mockImplementation((_command, _args, _options, callback) => {
      const child = new EventEmitter()
      queueMicrotask(() => { callback(null, 'token=npm_private', 'https://private.example/repo'); child.emit('close', 0, null) })
      return child
    })
    const manager = new PluginManager({
      homeDir: getHome, getAgentDir: getRoot, nodeExecutable: getNode,
      createSettingsManager, findExecutable: () => '/fixture/npm'
    })
    await manager.getInstalled()
    getHome.mockReturnValue(resolve('drift-home'))
    getRoot.mockReturnValue(resolve('drift-agent'))
    vi.stubEnv('HOME', resolve('ambient-home'))
    vi.stubEnv('USERPROFILE', resolve('ambient-profile'))
    vi.stubEnv('HOMEDRIVE', 'Z:')
    vi.stubEnv('HOMEPATH', '\\ambient')
    const source = 'https://private.example/repo'
    expect(await manager.install(source)).toEqual({ source, output: '插件命令已完成，请刷新实际已安装列表。' })
    getNode.mockReturnValue(resolve('drift-node'))
    await manager.uninstall(source)
    expect(getHome).toHaveBeenCalledOnce()
    expect(getRoot).toHaveBeenCalledOnce()
    expect(getNode).toHaveBeenCalledOnce()
    expect(createSettingsManager.mock.calls).toEqual([[home, root], [home, root], [home, root]])
    for (const [node, args, options] of mocks.execFile.mock.calls) {
      expect(node).toBe(process.execPath)
      expect(args[2]).toBe(source)
      expect(options.cwd).toBe(home)
      expect(options.env.HOME).toBe(home)
      expect(options.env.PI_CODING_AGENT_DIR).toBe(root)
      if (process.platform === 'win32') {
        const drive = win32.parse(home).root.replace(/[\\/]$/, '')
        expect(options.env.USERPROFILE).toBe(home)
        expect(options.env.HOMEDRIVE).toBe(drive)
        expect(options.env.HOMEPATH).toBe(home.slice(drive.length))
      }
    }
    await manager.shutdown()
  })

  it.each(['callback', 'throw'])('keeps %s CLI errors private without returning package logs', async mode => {
    const cause = new Error('https://user:secret@private.example/repo token=npm_private')
    mocks.execFile.mockImplementation((_command, _args, _options, callback) => {
      if (mode === 'throw') throw cause
      const child = new EventEmitter()
      queueMicrotask(() => { callback(cause, 'stdout token=npm_private', 'stderr https://private.example/repo'); child.emit('close', 1, null) })
      return child
    })
    const manager = new PluginManager({
      getAgentDir: () => root, createSettingsManager: () => settings(),
      nodeExecutable: () => process.execPath, findExecutable: () => '/fixture/npm'
    })
    const failure = await manager.install('npm:fixture').catch((error: unknown) => error)
    expect(failure).toMatchObject({ message: '插件操作失败', cause })
    expect(isClosedPluginCliFailure(failure)).toBe(mode === 'callback')
    await manager.shutdown()
  })

  it('keeps a native CLI failure local to its operation once the child closes', async () => {
    const source = 'npm:fixture'
    const child = new EventEmitter()
    const started = deferred<(error: Error | null, stdout: string, stderr: string) => void>()
    mocks.execFile.mockImplementationOnce((_node, _args, _options, callback) => {
      started.resolve(callback)
      return child
    }).mockImplementationOnce((_node, _args, _options, callback) => {
      const next = new EventEmitter()
      queueMicrotask(() => { callback(null, '', ''); next.emit('close', 0, null) })
      return next
    })
    const readPackages = vi.fn(() => [source])
    const manager = new PluginManager({
      homeDir: () => resolve('fixture-home'), getAgentDir: () => root, nodeExecutable: () => process.execPath,
      createSettingsManager: () => settings({ getPackages: readPackages }), findExecutable: () => '/fixture/npm'
    })
    const resourcesChanged = vi.fn()
    const domain = createNativeP5PluginsDomain({ manager, getScope: () => manager.getUserScope(),
      mutationAvailable: true, ownerGuard() {}, resourcesChanged })
    let intentRevision = 0
    const call = (operation: string, args: unknown) => domain.execute(operation, args, {
      target: null, ownerId: 1, intentRevision: ++intentRevision, assertCurrent() {}
    }) as Promise<NativePluginResponse>
    const prepare = async (action: 'install' | 'uninstall') => {
      const result = await call('prepare', { action, source })
      if (result.kind !== 'confirmation') throw new Error('Missing confirmation')
      return { ticket: result.ticket, confirmed: true }
    }

    const installedPage = { offset: 0, limit: 8 }
    await call('installed', installedPage)
    const confirmation = await prepare('install')
    const pending = call('apply', confirmation)
    const callback = await started.promise
    callback(new Error('SECRET package log'), '', '')
    const snapshot = await call('snapshot', {})
    expect(snapshot).toMatchObject({ mutationState: 'pending', available: { mutation: false } })
    await expect(prepare('uninstall')).rejects.toThrow('unavailable-or-busy')

    child.emit('close', 1, null)
    const failed = await pending
    expect(failed).toMatchObject({ kind: 'mutation', state: 'failed', warning: 'plugins.mutation-failed' })
    expect(JSON.stringify(failed)).not.toContain('SECRET')
    if (failed.kind !== 'mutation') throw new Error('Missing mutation result')
    expect(await call('snapshot', {})).toMatchObject({ mutationState: 'idle', mutationOperationId: failed.operationId,
      available: { mutation: true }, installedState: { state: 'unknown' } })
    expect(readPackages).toHaveBeenCalledOnce()
    expect(resourcesChanged).not.toHaveBeenCalled()
    expect(await call('installed', installedPage)).toMatchObject({ kind: 'page', items: [{ source }] })
    expect(readPackages).toHaveBeenCalledTimes(2)
    await expect(call('apply', confirmation)).rejects.toThrow('invalid-ticket')
    expect(mocks.execFile).toHaveBeenCalledOnce()

    const remove = await prepare('uninstall')
    expect(mocks.execFile).toHaveBeenCalledOnce()
    expect(await call('apply', remove)).toMatchObject({ state: 'succeeded', action: 'uninstall' })
    expect(mocks.execFile.mock.calls.map(([, args]) => args.slice(1))).toEqual([['install', source], ['remove', source]])
    expect(await call('operation', { operationId: failed.operationId })).toEqual(failed)
    expect(resourcesChanged).toHaveBeenCalledOnce()
    await domain.shutdown?.()
    await manager.shutdown()
  })

  it.each(['drain', 'flush'])('keeps SDK %s persistence diagnostics private after awaiting flush', async kind => {
    const cause = new Error('https://private.example/repo token=npm_private')
    const flush = vi.fn(async () => { if (kind === 'flush') throw cause })
    const drainErrors = vi.fn().mockReturnValueOnce([]).mockReturnValue([
      { scope: 'global', path: '/private/settings.json', error: cause }
    ])
    const manager = new PluginManager({
      getAgentDir: () => root,
      createSettingsManager: () => settings({ flush, drainErrors }),
      findExecutable: name => name === 'bun' ? '/fixture/bun' : null,
      createPackageManager: () => ({ installAndPersist: async () => undefined, removeAndPersist: async () => true })
    })
    await expect(manager.install('npm:fixture')).rejects.toMatchObject({ message: '无法保存 Pi 插件设置', cause })
    expect(flush).toHaveBeenCalledOnce()
    expect(drainErrors).toHaveBeenCalledTimes(kind === 'drain' ? 2 : 1)
    await manager.shutdown()
  })

  it('waits for the original child close after an execFile error callback', async () => {
    const child = new EventEmitter()
    const started = deferred<void>()
    let callback!: (error: Error | null, stdout: string, stderr: string) => void
    mocks.execFile.mockImplementation((_command, _args, options, cb) => {
      expect(options.env.PI_CODING_AGENT_DIR).toBe(root)
      callback = cb
      started.resolve()
      return child
    })
    const manager = new PluginManager({
      getAgentDir: () => root,
      createSettingsManager: () => settings(),
      nodeExecutable: () => process.execPath,
      findExecutable: (name) => name === 'npm' ? '/fixture/npm' : null
    })
    const remove = manager.uninstall('npm:fixture')
    const rejected = expect(remove).rejects.toMatchObject({ message: '插件操作失败', cause: expect.objectContaining({ message: 'spawn failed' }) })
    await started.promise
    const shutdown = manager.shutdown()
    let done = false
    void shutdown.then(() => { done = true })
    callback(new Error('spawn failed'), '', '')
    await Promise.resolve()
    expect(done).toBe(false)
    child.emit('close', -2, null)
    await rejected
    await shutdown
    expect(done).toBe(true)
  })
})
