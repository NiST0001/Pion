import type { ModelRuntime } from '@earendil-works/pi-coding-agent'
import { describe, expect, it, vi } from 'vitest'
import { ProviderAuthService } from '../../src/main/provider-auth'

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej })
  return { promise, resolve, reject }
}

const interaction = () => ({ prompt: vi.fn(async () => ''), notify: vi.fn() })

function fixture(overrides: Partial<ModelRuntime> = {}): ModelRuntime {
  const provider = { id: 'fixture', name: 'Fixture', auth: { oauth: { name: 'OAuth' } }, getModels: () => [] }
  return {
    getProvider: () => provider,
    getProviders: () => [provider],
    getProviderAuthStatus: () => ({ configured: false }),
    getAvailableSnapshot: () => [],
    listCredentials: async () => [],
    login: async () => ({ type: 'oauth', access: 'fixture', refresh: 'fixture', expires: 1 }),
    logout: async () => undefined,
    ...overrides
  } as unknown as ModelRuntime
}

describe('ProviderAuthService shutdown', () => {
  it('stays lazy, closes admission synchronously and returns one shared promise', async () => {
    const create = vi.fn(async () => fixture())
    const settings = vi.fn(() => { throw new Error('unexpected settings') })
    const service = new ProviderAuthService(create, settings)
    const shutdown = service.shutdown()
    expect(service.shutdown()).toBe(shutdown)
    await expect(service.listAvailableModels()).rejects.toThrow('shutting down')
    await expect(service.listProviders()).rejects.toThrow('shutting down')
    await expect(service.login('fixture', 'oauth', interaction())).rejects.toThrow('shutting down')
    await expect(service.logout('fixture')).rejects.toThrow('shutting down')
    await shutdown
    expect(create).not.toHaveBeenCalled()
    expect(settings).not.toHaveBeenCalled()
  })

  it('registers creation before synchronous factory re-entry and retains invalidated creations', async () => {
    const first = deferred<ModelRuntime>()
    const second = deferred<ModelRuntime>()
    let service!: ProviderAuthService
    let nested!: Promise<unknown>
    let shutdown!: Promise<void>
    let calls = 0
    const create = vi.fn(() => {
      if (++calls === 1) {
        // Re-entry shares the already-published runtime promise.
        nested = service.listAvailableModels()
        service.invalidate()
        return first.promise
      }
      shutdown = service.shutdown()
      return second.promise
    })
    service = new ProviderAuthService(create)
    const outer = service.listAvailableModels()
    const replacement = service.listAvailableModels()
    expect(create).toHaveBeenCalledTimes(2)
    let settled = false
    void shutdown.then(() => { settled = true })
    second.resolve(fixture())
    await replacement
    await Promise.resolve()
    expect(settled).toBe(false)
    first.resolve(fixture())
    await Promise.all([outer, nested, shutdown])
    expect(settled).toBe(true)
  })

  it('waits for a synchronously re-entrant shutdown when factory creation rejects', async () => {
    const creation = deferred<ModelRuntime>()
    const failure = new Error('fixture factory failure')
    let service!: ProviderAuthService
    let shutdown!: Promise<void>
    const create = vi.fn(() => {
      shutdown = service.shutdown()
      return creation.promise
    })
    service = new ProviderAuthService(create)
    const result = service.listAvailableModels()
    const rejected = expect(result).rejects.toBe(failure)
    let settled = false
    void shutdown.then(() => { settled = true })
    await Promise.resolve()
    expect(settled).toBe(false)
    creation.reject(failure)
    await rejected
    await shutdown
    expect(settled).toBe(true)
    await expect(service.listAvailableModels()).rejects.toThrow('shutting down')
    expect(create).toHaveBeenCalledOnce()
  })

  it('waits for admitted list and logout operations even when one rejects', async () => {
    const credentials = deferred<never[]>()
    const logout = deferred<void>()
    const credentialStarted = deferred<void>()
    const logoutStarted = deferred<void>()
    const runtime = fixture({
      listCredentials: vi.fn(() => { credentialStarted.resolve(); return credentials.promise }),
      logout: vi.fn(() => { logoutStarted.resolve(); return logout.promise })
    })
    const service = new ProviderAuthService(async () => runtime)
    const list = service.listProviders()
    const failure = new Error('fixture failure')
    const loggedOut = service.logout('fixture')
    const rejected = expect(loggedOut).rejects.toBe(failure)
    await Promise.all([credentialStarted.promise, logoutStarted.promise])
    const shutdown = service.shutdown()
    let settled = false
    void shutdown.then(() => { settled = true })
    logout.reject(failure)
    await rejected
    await Promise.resolve()
    expect(settled).toBe(false)
    credentials.resolve([])
    await list
    await shutdown
    expect(settled).toBe(true)
  })

  it('waits for cancelled login and the real device settings flush, preserving its interaction', async () => {
    const login = deferred<void>()
    const flush = deferred<void>()
    const started = deferred<void>()
    const flushing = deferred<void>()
    const controller = new AbortController()
    const cancellation = new Error('fixture cancelled')
    const settings = {
      getOrCreateDeviceId: vi.fn(() => 'fixture-device'),
      drainErrors: vi.fn(() => []),
      flush: vi.fn(() => { flushing.resolve(); return flush.promise })
    }
    const runtime = fixture({
      login: vi.fn<ModelRuntime['login']>(async (_provider, _type, received, options) => {
        expect(received.signal).toBe(controller.signal)
        options!.getDeviceId!()
        started.resolve()
        await login.promise
        throw cancellation
      })
    })
    const service = new ProviderAuthService(async () => runtime, () => settings)
    const result = service.login('fixture', 'oauth', { ...interaction(), signal: controller.signal })
    const rejected = expect(result).rejects.toBe(cancellation)
    await started.promise
    const shutdown = service.shutdown()
    let settled = false
    void shutdown.then(() => { settled = true })
    controller.abort()
    login.resolve()
    await flushing.promise
    await Promise.resolve()
    expect(settled).toBe(false)
    flush.resolve()
    await rejected
    await shutdown
    expect(settled).toBe(true)
    expect(settings.flush).toHaveBeenCalledOnce()
  })
})
