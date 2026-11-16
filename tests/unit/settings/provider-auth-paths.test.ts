import { ModelRuntime, SettingsManager } from '@earendil-works/pi-coding-agent'
import { afterEach, expect, it, vi } from 'vitest'
import { join, resolve } from 'node:path'
import { ProviderAuthService } from '../../../src/main/provider-auth'

afterEach(() => vi.restoreAllMocks())

it('scopes runtime files and lazy global device settings to each explicit SDK root', async () => {
  const settings = {
    getOrCreateDeviceId: vi.fn(() => 'fixture-device'), flush: vi.fn(async () => {}), drainErrors: vi.fn(() => [])
  }
  const login = vi.fn<ModelRuntime['login']>(async (_provider, _type, _interaction, options) => {
    options!.getDeviceId!()
    return { type: 'oauth', access: 'fixture', refresh: 'fixture', expires: 1 }
  })
  const runtime = {
    getAvailableSnapshot: () => [],
    getProvider: () => ({ name: 'Fixture', auth: { oauth: {} } }), login
  } as unknown as ModelRuntime
  const createRuntime = vi.spyOn(ModelRuntime, 'create').mockResolvedValue(runtime)
  const createSettings = vi.spyOn(SettingsManager, 'create').mockReturnValue(settings as unknown as SettingsManager)
  const roots = ['first', 'second'].map(folder => resolve('fixture', folder))
  const services = roots.map(root => ProviderAuthService.forAgentDir(root))
  expect(createRuntime).not.toHaveBeenCalled()
  expect(createSettings).not.toHaveBeenCalled()
  for (const [index, service] of services.entries()) {
    await service.listAvailableModels()
    expect(createRuntime).toHaveBeenNthCalledWith(index + 1, {
      authPath: join(roots[index], 'auth.json'), modelsPath: join(roots[index], 'models.json'),
      modelsStorePath: join(roots[index], 'models-store.json'), allowModelNetwork: false
    })
  }
  expect(createSettings).not.toHaveBeenCalled()
  for (const [index, service] of services.entries()) {
    await service.login('fixture', 'oauth', { prompt: vi.fn(async () => ''), notify: vi.fn() })
    expect(createSettings).toHaveBeenNthCalledWith(index + 1, process.cwd(), roots[index], { projectTrusted: false })
  }
  expect(settings.flush).toHaveBeenCalledTimes(2)
  expect(createRuntime).toHaveBeenCalledTimes(2)
})

it('retries a failed factory only in its explicit root', async () => {
  const failure = new Error('fixture unavailable')
  const create = vi.spyOn(ModelRuntime, 'create').mockRejectedValue(failure)
  const service = ProviderAuthService.forAgentDir(resolve('fixture', 'agent'))
  await expect(service.listAvailableModels()).rejects.toBe(failure)
  await expect(service.listAvailableModels()).rejects.toBe(failure)
  expect(create).toHaveBeenCalledTimes(2)
  expect(create.mock.calls[1][0]).toEqual(create.mock.calls[0][0])
})

it.each(['', 'relative/path', '/invalid\0root'])('rejects an invalid explicit SDK root before any SDK service: %j', (root) => {
  const runtime = vi.spyOn(ModelRuntime, 'create')
  const settings = vi.spyOn(SettingsManager, 'create')
  expect(() => ProviderAuthService.forAgentDir(root)).toThrow('SDK agent directory')
  expect(runtime).not.toHaveBeenCalled()
  expect(settings).not.toHaveBeenCalled()
})
