import { readFile } from 'node:fs/promises'
import { describe, expect, it, vi } from 'vitest'
import { createNativeModelCatalog, projectNativeCatalogModel, type NativeCatalogSdk } from '../../../../src/host/native/business/model-catalog'

const model = (id = 'exact') => ({ provider: 'provider', id, name: 'Model name', api: 'physical-api', reasoning: true,
  contextWindow: 32000, maxTokens: 4096, cost: { input: 1, output: 2, cacheRead: 0.5, cacheWrite: 1 },
  baseUrl: 'PRIVATE_ENDPOINT', headers: { Authorization: 'PRIVATE_SECRET' } })
function fixture() {
  const configured = { getProviderIds: () => ['configured'], getProvider: (id: string) => id === 'configured' ? { name: 'Explicit' } : undefined, getError: () => undefined }
  const sdk: NativeCatalogSdk = {
    loadConfig: vi.fn().mockResolvedValue(configured),
    builtinProviders: vi.fn(() => [{ id: 'provider', name: 'Public provider', getModels: () => [model()] }]),
    compose: vi.fn(id => ({ id, name: 'Configured display', getModels: () => [{ ...model('configured-id'), provider: id }] })),
    radiusProvider: vi.fn(() => { throw new Error('unexpected radius factory') })
  }
  const loadSdk = vi.fn().mockResolvedValue(sdk)
  const catalog = createNativeModelCatalog({ agentDir: '/explicit/sdk-root', loadSdk })
  return { sdk, configured, loadSdk, catalog }
}
describe('native fixed SDK cold model metadata', () => {
  it('is inert until explicit read, uses the fixed root and includes built-in plus configured exact IDs', async () => {
    const h = fixture()
    expect(h.loadSdk).not.toHaveBeenCalled()
    const result = await h.catalog.read()
    expect(h.sdk.loadConfig).toHaveBeenCalledWith('/explicit/sdk-root/models.json')
    expect(result.models.map(item => [item.provider, item.id, item.api, item.transport])).toEqual([
      ['provider', 'exact', 'physical-api', 'physical-api'], ['configured', 'configured-id', 'physical-api', 'physical-api']
    ])
    expect(result.providers).toEqual([{ id: 'provider', name: 'Public provider', configured: 'unknown' },
      { id: 'configured', name: 'Configured display', configured: 'unknown' }])
    expect(JSON.stringify(result)).not.toMatch(/PRIVATE_/u)
    await h.catalog.shutdown()
  })
  it('preserves configuration errors rather than publishing an empty catalog or fallback', async () => {
    const h = fixture()
    vi.mocked(h.sdk.loadConfig).mockResolvedValue({ ...h.configured, getError: () => 'PRIVATE_FILE_ERROR' })
    await expect(h.catalog.read()).rejects.toThrow('invalid or unavailable')
    expect(h.sdk.builtinProviders).not.toHaveBeenCalled()
    expect(h.sdk.compose).not.toHaveBeenCalled()
    await h.catalog.shutdown()
  })
  it('rejects duplicate IDs and metadata getters without executing accessors', async () => {
    const h = fixture()
    vi.mocked(h.sdk.builtinProviders).mockReturnValue([{ id: 'provider', name: 'Provider', getModels: () => [model(), model()] }])
    await expect(h.catalog.read()).rejects.toThrow('Duplicate')
    const getter = vi.fn(() => 'secret')
    const hostile = Object.defineProperty(model(), 'id', { get: getter })
    expect(() => projectNativeCatalogModel(hostile, 'provider')).toThrow('accessor')
    expect(getter).not.toHaveBeenCalled()
    await h.catalog.shutdown()
  })
  it('shares actual work and keeps shutdown waiting after retirement until the original load settles', async () => {
    const h = fixture()
    let resolve!: (value: Awaited<ReturnType<NativeCatalogSdk['loadConfig']>>) => void
    let entered!: () => void
    const admitted = new Promise<void>(done => { entered = done })
    vi.mocked(h.sdk.loadConfig).mockImplementation(() => { entered(); return new Promise(done => { resolve = done }) })
    const original = h.catalog.read()
    expect(h.catalog.read()).toBe(original)
    const rejected = expect(original).rejects.toThrow('retired')
    await admitted
    let drained = false
    const closing = h.catalog.shutdown().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    expect(() => h.catalog.read()).toThrow('retired')
    resolve(h.configured)
    await rejected
    await closing
    expect(h.sdk.loadConfig).toHaveBeenCalledTimes(1)
    expect(h.sdk.builtinProviders).not.toHaveBeenCalled()
  })
  it('keeps source composition outside runtime, auth, cache locks and extension execution', async () => {
    const source = await readFile(new URL('../../../../src/host/native/business/model-catalog.ts', import.meta.url), 'utf8')
    expect(source).not.toMatch(/ModelRuntime\.create|ensureBackend|createAgentSession|\.getAuth\(|\.refreshModels\(|FileModelsStore|auth\.json|builtinProviders\(\)\s*\{/u)
    expect(source).toContain("pkg.version !== '1.4.0'")
    expect(source).toContain("'Model catalog SDK source mismatch'")
    expect(source).toContain('validator.Check(parsed)')
    expect(source).toContain('constants.O_NOFOLLOW')
    expect(source).toContain('unknownCloses.add({ handle, wait })')
    expect(source).toContain("resolveNativeCatalogSdkPaths(typeof __filename === 'string' ? __filename : import.meta.url)")
    expect(source).toContain('nodeModule.findPackageJSON')
    expect(source).toContain('createRequire(from)')
    expect(source).not.toContain('import.meta.resolve(')
    expect(source).toContain('describeNativeCatalogSdkPaths(options.fixedPaths)')
    expect(source).toContain('const { codingRoot, aiRoot } = fixedPaths ??')
    expect(source).toContain('app.asar.unpacked')
    expect(source).toContain("pathToFileURL(path).href")
  })
})
