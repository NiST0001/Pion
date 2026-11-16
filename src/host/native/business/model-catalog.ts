/** Explicit-open, credential-blind catalog. This owns no ModelRuntime, backend or
 * request capability. Built-in provider constructors below are the SDK's pure
 * metadata collection; refresh/auth/stream methods are never invoked. */
import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { open } from 'node:fs/promises'
import { dirname, isAbsolute, join } from 'node:path'
import * as nodeModule from 'node:module'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import { pathToFileURL } from 'node:url'
import { nativeModelText, type NativeCatalogModel, type NativeModelCatalogMetadata } from '../../../shared/desktop-protocol/native-p4-models'
export type { NativeCatalogModel, NativeModelCatalogMetadata } from '../../../shared/desktop-protocol/native-p4-models'

export const NATIVE_MODEL_CATALOG_LIMIT = 32768
export const NATIVE_MODEL_CATALOG_BYTES = 4 * 1024 * 1024
const FILE_LIMIT = 8 * 1024 * 1024
interface Config {
  getProviderIds(): string[]
  getProvider(id: string): { oauth?: string; baseUrl?: string; name?: string } | undefined
  getError(): string | undefined
}
interface Provider { id: string; name: string; getModels(): unknown[] }
/** Test seam is a trusted composition port, never a renderer-supplied callback. */
export interface NativeCatalogSdk {
  loadConfig(path: string): Promise<Config>
  builtinProviders(): Provider[]
  radiusProvider(options: { id: string; name: string; gateway: string }): Provider
  compose(id: string, base: Provider | undefined, config: Config): Provider
}
const pinned = {
  'providers/all.js': 'b152eb706e7968debded248f538fda008869e93fea2042ba089fe64793c40340',
  'core/model-config.js': 'b4ecb1165c328fdb5f8b767519f2b632c31737f86d0ce1d7a05959e7c8354d93',
  'core/provider-composer.js': '7ec4af06726158fa34377bed34fbb378d2d39c5c9d51ae5640ac459a4c78bec4',
  'utils/json.js': 'af872ad0c998359d86a61b0b60079f39c2bb8aac94bfcc9e084db42c5b889782',
  'utils/text.js': 'e5520be5740ddb7d67ebd09ef33ea2aee2e360925593ad3a7842b6534304a0f3'
} as const
// A failed close preserves both the actual handle and an unresolved original
// reader. Retire/shutdown retain their existing slot; there is no close retry.
const unknownCloses = new Set<{ handle: Awaited<ReturnType<typeof open>>; wait: Promise<never> }>()
async function boundedFile(path: string): Promise<Buffer> {
  const handle = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW)
  try {
    const before = await handle.stat()
    if (!before.isFile() || before.size > FILE_LIMIT) throw new Error('Model catalog file exceeds budget')
    const chunks: Buffer[] = []
    let size = 0
    for (;;) {
      const chunk = Buffer.alloc(Math.min(65536, FILE_LIMIT + 1 - size))
      const { bytesRead } = await handle.read(chunk, 0, chunk.length, null)
      if (bytesRead === 0) break
      size += bytesRead
      if (size > FILE_LIMIT) throw new Error('Model catalog file exceeds budget')
      chunks.push(chunk.subarray(0, bytesRead))
    }
    const after = await handle.stat()
    if (before.dev !== after.dev || before.ino !== after.ino || before.size !== after.size
      || before.mtimeMs !== after.mtimeMs || before.ctimeMs !== after.ctimeMs || size !== after.size) throw new Error('Model catalog file changed during read')
    return Buffer.concat(chunks, size)
  } finally {
    try { await handle.close() }
    catch { const wait = new Promise<never>(() => undefined); unknownCloses.add({ handle, wait }); await wait }
  }
}
export interface NativeCatalogFixedPaths { codingRoot: string; aiRoot: string }
/** Lexical snapshot only: public library roots are separate from the profile. */
export function describeNativeCatalogSdkPaths(paths: NativeCatalogFixedPaths): Readonly<NativeCatalogFixedPaths> {
  if (!paths || ![paths.codingRoot, paths.aiRoot].every(path => typeof path === 'string' && isAbsolute(path) && !path.includes('\0'))) throw new Error('Explicit fixed SDK roots required')
  return Object.freeze({ codingRoot: unpacked(paths.codingRoot), aiRoot: unpacked(paths.aiRoot) })
}
const unpacked = (path: string) => path.replace(/([/\\])app\.asar([/\\])/u, '$1app.asar.unpacked$2')
/** Public package locator only. Modern Node handles import-only exports through
 * findPackageJSON; older CJS hosts inspect ancestor node_modules package metadata.
 * No profile, environment configuration root, or SDK runtime is consulted. */
export async function resolveNativeCatalogSdkPaths(anchor: string | URL): Promise<NativeCatalogFixedPaths> {
  const base = anchor instanceof URL ? fileURLToPath(anchor) : anchor.startsWith('file:') ? fileURLToPath(anchor) : anchor
  if (!isAbsolute(base)) throw new Error('Absolute public library anchor required')
  const locate = async (name: string, from: string): Promise<string> => {
    if (typeof nodeModule.findPackageJSON === 'function') {
      try {
        const path = nodeModule.findPackageJSON(name, pathToFileURL(from))
        if (path) return unpacked(dirname(path))
      } catch (error) {
        if (!['MODULE_NOT_FOUND', 'ERR_MODULE_NOT_FOUND', 'ERR_PACKAGE_PATH_NOT_EXPORTED'].includes((error as NodeJS.ErrnoException).code ?? '')) throw error
      }
    }
    const require = createRequire(from)
    try { return unpacked(dirname(require.resolve(`${name}/package.json`))) }
    catch (error) {
      if (!['MODULE_NOT_FOUND', 'ERR_PACKAGE_PATH_NOT_EXPORTED'].includes((error as NodeJS.ErrnoException).code ?? '')) throw error
    }
    for (let directory = dirname(from);;) {
      const root = unpacked(join(directory, 'node_modules', name))
      try { await boundedFile(join(root, 'package.json')); return root }
      catch (error) { if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error }
      const parent = dirname(directory)
      if (parent === directory) break
      directory = parent
    }
    throw new Error('Public model catalog package unavailable; explicit library roots required')
  }
  const codingRoot = await locate('@earendil-works/pi-coding-agent', base)
  const aiRoot = await locate('@earendil-works/pi-ai', join(codingRoot, 'package.json'))
  return describeNativeCatalogSdkPaths({ codingRoot, aiRoot })
}
async function loadFixedSdk(fixedPaths?: NativeCatalogFixedPaths): Promise<NativeCatalogSdk> {
  const { codingRoot, aiRoot } = fixedPaths ?? await resolveNativeCatalogSdkPaths(typeof __filename === 'string' ? __filename : import.meta.url)
  const allPath = join(aiRoot, 'dist/providers/all.js')
  for (const root of [codingRoot, aiRoot]) {
    const pkg = JSON.parse((await boundedFile(join(root, 'package.json'))).toString('utf8')) as { version?: unknown }
    if (pkg.version !== '1.4.0') throw new Error('Model catalog SDK version unsupported')
  }
  const paths = [allPath, ...Object.keys(pinned).slice(1).map(path => join(codingRoot, 'dist', path))]
  const hashes = Object.values(pinned)
  for (const [index, path] of paths.entries()) {
    if (createHash('sha256').update(await boundedFile(path)).digest('hex') !== hashes[index]) throw new Error('Model catalog SDK source mismatch')
  }
  // Private credential-blind composition is pinned above; the public runtime
  // factory also loads AuthStorage and availability, so it stays outside here.
  const [catalog, config, composer, json, text] = await Promise.all(paths.map(path => import(/* @vite-ignore */ pathToFileURL(path).href)))
  const { Compile } = await import('typebox/compile')
  if (typeof catalog.builtinProviders !== 'function' || typeof catalog.radiusProvider !== 'function'
    || typeof config.ModelConfig?.load !== 'function' || typeof composer.composeModelProvider !== 'function') throw new Error('Model catalog exports unsupported')
  const validator = Compile(config.ModelsConfigSchema)
  return { builtinProviders: catalog.builtinProviders, radiusProvider: catalog.radiusProvider,
    async loadConfig(path) {
      let bytes: Buffer
      try { bytes = await boundedFile(path) }
      catch (error) {
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') return new config.ModelConfig(new Map())
        throw new Error('Model configuration unavailable')
      }
      // The original parser + schema and immutable snapshot class are reused;
      // bounded reads replace ModelConfig.load's unbounded readFile. Values stay
      // private: no interpolation, command resolution, auth file or cached key.
      const parsed: unknown = JSON.parse(json.stripJsonComments(text.stripBom(bytes.toString('utf8'))))
      if (!validator.Check(parsed)) throw new Error('Model configuration invalid')
      const providers = (parsed as { providers: Record<string, unknown> }).providers
      if (Object.keys(providers).length > 4096) throw new Error('Model providers exceed budget')
      const freeze = (value: unknown): unknown => {
        if (value && typeof value === 'object' && !Object.isFrozen(value)) {
          for (const child of Object.values(value)) freeze(child)
          Object.freeze(value)
        }
        return value
      }
      return new config.ModelConfig(new Map(Object.entries(providers).map(([id, value]) => [id, freeze(value)])))
    }, compose: composer.composeModelProvider }
}
function field(value: unknown, key: string): unknown {
  if (!value || typeof value !== 'object') throw new Error('Invalid model catalog metadata')
  const descriptor = Object.getOwnPropertyDescriptor(value, key)
  if (descriptor && !('value' in descriptor)) throw new Error('Model catalog accessor rejected')
  return descriptor?.value
}
function label(value: unknown): string {
  if (typeof value !== 'string' || !value.length || value.length > 256 || /[\u0000-\u001f\u007f]/u.test(value)) throw new Error('Invalid catalog label')
  return value
}
function number(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) throw new Error('Invalid model catalog number')
  return value
}
export function projectNativeCatalogModel(raw: unknown, provider: string): NativeCatalogModel {
  if (field(raw, 'provider') !== provider) throw new Error('Model catalog provider mismatch')
  const api = nativeModelText(field(raw, 'api'), 64)
  const rawCost = field(raw, 'cost')
  return { provider, id: nativeModelText(field(raw, 'id')), name: label(field(raw, 'name')), api, transport: api,
    reasoning: field(raw, 'reasoning') === true,
    contextWindow: number(field(raw, 'contextWindow')), maxTokens: number(field(raw, 'maxTokens')),
    cost: { input: number(field(rawCost, 'input')), output: number(field(rawCost, 'output')),
      cacheRead: number(field(rawCost, 'cacheRead')), cacheWrite: number(field(rawCost, 'cacheWrite')) } }
}
export function createNativeModelCatalog(options: { agentDir: string; fixedPaths?: NativeCatalogFixedPaths; loadSdk?: () => Promise<NativeCatalogSdk> }) {
  if (!isAbsolute(options.agentDir)) throw new Error('Explicit absolute model catalog root required')
  const fixedPaths = options.fixedPaths === undefined ? undefined : describeNativeCatalogSdkPaths(options.fixedPaths)
  const modelsPath = join(options.agentDir, 'models.json')
  let retired = false
  let pending: Promise<NativeModelCatalogMetadata> | null = null
  const assertOpen = () => { if (retired) throw new Error('Model catalog retired') }
  async function load(): Promise<NativeModelCatalogMetadata> {
    // Only the fixed-root models.json is read. ENOENT alone means empty;
    // parser/schema/composer failures leave prior host/UI snapshots untouched.
    assertOpen()
    const sdk = await (options.loadSdk ? options.loadSdk() : loadFixedSdk(fixedPaths)); assertOpen()
    const config = await sdk.loadConfig(modelsPath); assertOpen()
    if (config.getError()) throw new Error('Model configuration invalid or unavailable')
    const bases = sdk.builtinProviders()
    const configured = config.getProviderIds()
    if (!Array.isArray(bases) || !Array.isArray(configured) || bases.length > 4096 || configured.length > 4096) throw new Error('Model providers exceed budget')
    const byId = new Map(bases.map(base => [nativeModelText(field(base, 'id'), 128), base]))
    if (byId.size !== bases.length) throw new Error('Duplicate catalog provider')
    const providers: NativeModelCatalogMetadata['providers'] = []
    const models: NativeCatalogModel[] = []
    for (const id of new Set([...byId.keys(), ...configured])) {
      nativeModelText(id, 128)
      const definition = config.getProvider(id)
      let base = byId.get(id)
      if (definition?.oauth === 'radius' && definition.baseUrl) base = sdk.radiusProvider({ id, name: definition.name ?? id, gateway: definition.baseUrl.replace(/\/v1\/?$/u, '') })
      const provider = definition ? sdk.compose(id, base, config) : base
      if (!provider || field(provider, 'id') !== id) throw new Error('Model catalog composition unavailable')
      providers.push({ id, name: label(field(provider, 'name')), configured: 'unknown' })
      const getModels = field(provider, 'getModels')
      if (typeof getModels !== 'function') throw new Error('Model catalog reader unavailable')
      const entries: unknown = getModels.call(provider)
      if (!Array.isArray(entries) || entries.length + models.length > NATIVE_MODEL_CATALOG_LIMIT) throw new Error('Model catalog exceeds budget')
      const ids = new Set<string>()
      for (const entry of entries) {
        const model = projectNativeCatalogModel(entry, id)
        if (ids.has(model.id)) throw new Error('Duplicate catalog model')
        ids.add(model.id); models.push(model)
      }
    }
    assertOpen()
    const result: NativeModelCatalogMetadata = { source: 'fixed-sdk-builtin-and-models-json', providers, models }
    if (Buffer.byteLength(JSON.stringify(result), 'utf8') > NATIVE_MODEL_CATALOG_BYTES) throw new Error('Model catalog metadata exceeds byte budget')
    return result
  }
  return {
    read(): Promise<NativeModelCatalogMetadata> {
      assertOpen()
      if (!pending) {
        const work = Promise.resolve().then(load)
        pending = work
        const release = () => { if (pending === work) pending = null }
        void work.then(release, release)
      }
      return pending
    },
    retire() { retired = true },
    async shutdown() { retired = true; await pending?.catch(() => undefined) }
  }
}
