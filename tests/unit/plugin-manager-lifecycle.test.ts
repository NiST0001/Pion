import { EventEmitter } from 'node:events'
import { resolve } from 'node:path'
import type { SettingsManager } from '@earendil-works/pi-coding-agent'
import { afterEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  execFile: vi.fn(),
  install: vi.fn(),
  remove: vi.fn(),
  getAgentDir: vi.fn()
}))
vi.mock('node:child_process', () => ({ execFile: mocks.execFile }))
vi.mock('../../src/main/pi-runtime', () => ({ piCliPath: () => '/fixture/cli.js' }))
vi.mock('@earendil-works/pi-coding-agent', () => ({
  getAgentDir: mocks.getAgentDir,
  SettingsManager: { create: vi.fn() },
  DefaultPackageManager: class {
    installAndPersist = mocks.install
    removeAndPersist = mocks.remove
  }
}))

import { PluginManager } from '../../src/main/plugin-manager'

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
  getNpmCommand: () => undefined,
  flush: async () => undefined,
  drainErrors: () => [],
  ...extra
} as unknown as SettingsManager)

afterEach(() => {
  vi.unstubAllGlobals()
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
      return Promise.resolve({ ok: true, text: () => body.promise })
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
    const failure = new Error('sdk failure')
    mocks.install.mockImplementation(() => { started.resolve(); return sdk.promise })
    const manager = new PluginManager({
      getAgentDir: () => root,
      findExecutable: (name) => name === 'bun' ? '/fixture/bun' : null,
      createSettingsManager: () => settings({ flush: () => { flushing.resolve(); return flush.promise } })
    })
    const install = manager.install('npm:fixture')
    const rejected = expect(install).rejects.toBe(failure)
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
    const rejected = expect(remove).rejects.toThrow('spawn failed')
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
