/** Explicit-open, credential-blind catalog. This owns no ModelRuntime, backend or
 * request capability. Built-in provider constructors below are the SDK's pure
 * metadata collection; refresh/auth/stream methods are never invoked. */
import { constants } from 'node:fs'
import { open } from 'node:fs/promises'
import { dirname, isAbsolute, join } from 'node:path'
import * as nodeModule from 'node:module'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import { pathToFileURL } from 'node:url'
import { nativeModelText, type NativeCatalogModel, type NativeModelCatalogMetadata as WireCatalogMetadata } from '../../../shared/desktop-protocol/native-p4-models'
import { checkSdkCatalog } from './sdk-catalog-pins.mjs'
export type { NativeCatalogModel } from '../../../shared/desktop-protocol/native-p4-models'

type CatalogProvider = Readonly<WireCatalogMetadata['providers'][number]>
type CatalogModel = Readonly<Omit<NativeCatalogModel, 'cost'>> & { readonly cost: Readonly<NativeCatalogModel['cost']> }
/** Complete, credential-blind catalog shared in-process before visibility and paging. */
export interface NativeModelCatalogMetadata {
  readonly source: WireCatalogMetadata['source']
  readonly providers: readonly CatalogProvider[]
  readonly models: readonly CatalogModel[]
}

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
  const roots = fixedPaths ?? await resolveNativeCatalogSdkPaths(typeof __filename === 'string' ? __filename : import.meta.url)
  const { all, config: configPath, composer: composerPath, json: jsonPath, text: textPath } = await checkSdkCatalog(roots, undefined, boundedFile)
  // Private credential-blind composition is pinned above; the public runtime
  // factory also loads AuthStorage and availability, so it stays outside here.
  const [catalog, config, composer] = await Promise.all([all, configPath, composerPath, jsonPath, textPath]
    .map(path => import(/* @vite-ignore */ pathToFileURL(path).href)))
  if (typeof catalog.builtinProviders !== 'function' || typeof catalog.radiusProvider !== 'function'
    || typeof config.ModelConfig?.load !== 'function' || typeof composer.composeModelProvider !== 'function') throw new Error('Model catalog exports unsupported')
  return { builtinProviders: catalog.builtinProviders, radiusProvider: catalog.radiusProvider,
    // Reuse the SDK's ordinary metadata parser and error state. No credential
    // lookup, runtime construction or extra whole-file quota on this path.
    loadConfig: path => config.ModelConfig.load(path), compose: composer.composeModelProvider }
}
function field(value: unknown, key: string): unknown {
  if (!value || typeof value !== 'object') throw new Error('Invalid model catalog metadata')
  const descriptor = Object.getOwnPropertyDescriptor(value, key)
  if (descriptor && !('value' in descriptor)) throw new Error('Model catalog accessor rejected')
  return descriptor?.value
}
export function nativeCatalogLabel(value: unknown): string {
  if (typeof value !== 'string' || !value.length || value.length > 256 || /[\u0000-\u001f\u007f]/u.test(value)) throw new Error('Invalid catalog label')
  return value
}
function number(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) throw new Error('Invalid model catalog number')
  return value
}
function projectCatalogProvider(raw: unknown, id = nativeModelText(field(raw, 'id'), 128)): CatalogProvider {
  return Object.freeze({ id, name: nativeCatalogLabel(field(raw, 'name')), configured: 'unknown' })
}
export function projectNativeCatalogModel(raw: unknown, expectedProvider?: string): CatalogModel {
  const provider = nativeModelText(field(raw, 'provider'), 128)
  if (expectedProvider !== undefined && provider !== expectedProvider) throw new Error('Model catalog provider mismatch')
  const api = nativeModelText(field(raw, 'api'), 64)
  const rawCost = field(raw, 'cost')
  return Object.freeze({ provider, id: nativeModelText(field(raw, 'id')), name: nativeCatalogLabel(field(raw, 'name')), api, transport: api,
    reasoning: field(raw, 'reasoning') === true,
    contextWindow: number(field(raw, 'contextWindow')), maxTokens: number(field(raw, 'maxTokens')),
    cost: Object.freeze({ input: number(field(rawCost, 'input')), output: number(field(rawCost, 'output')),
      cacheRead: number(field(rawCost, 'cacheRead')), cacheWrite: number(field(rawCost, 'cacheWrite')) }) })
}

// The source string is public metadata, not proof of projection. Only an exact
// object created here is reusable, and its entire data graph stays frozen.
const projectedCatalogs = new WeakSet<NativeModelCatalogMetadata>()
function catalogMetadata(providers: CatalogProvider[], models: CatalogModel[]): NativeModelCatalogMetadata {
  const value: NativeModelCatalogMetadata = Object.freeze({ source: 'fixed-sdk-builtin-and-models-json',
    providers: Object.freeze(providers), models: Object.freeze(models) })
  projectedCatalogs.add(value)
  return value
}
function projectCatalogRows<T>(rows: unknown, project: (row: unknown) => T): T[] {
  if (!Array.isArray(rows)) throw new Error('Invalid model catalog metadata')
  const values: T[] = []
  for (let index = 0; index < rows.length; index++) values.push(project(field(rows, String(index))))
  return values
}
export function adoptNativeCatalogMetadata(raw: NativeModelCatalogMetadata): NativeModelCatalogMetadata {
  if (projectedCatalogs.has(raw)) return raw
  return catalogMetadata(projectCatalogRows(field(raw, 'providers'), projectCatalogProvider),
    projectCatalogRows(field(raw, 'models'), projectNativeCatalogModel))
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
    if (!Array.isArray(bases) || !Array.isArray(configured)) throw new Error('Invalid model providers metadata')
    const byId = new Map(bases.map(base => [nativeModelText(field(base, 'id'), 128), base]))
    if (byId.size !== bases.length) throw new Error('Duplicate catalog provider')
    const providers: CatalogProvider[] = []
    const models: CatalogModel[] = []
    for (const id of new Set([...byId.keys(), ...configured])) {
      nativeModelText(id, 128)
      const definition = config.getProvider(id)
      let base = byId.get(id)
      if (definition?.oauth === 'radius' && definition.baseUrl) base = sdk.radiusProvider({ id, name: definition.name ?? id, gateway: definition.baseUrl.replace(/\/v1\/?$/u, '') })
      const provider = definition ? sdk.compose(id, base, config) : base
      if (!provider || field(provider, 'id') !== id) throw new Error('Model catalog composition unavailable')
      providers.push(projectCatalogProvider(provider, id))
      const getModels = field(provider, 'getModels')
      if (typeof getModels !== 'function') throw new Error('Model catalog reader unavailable')
      const entries: unknown = getModels.call(provider)
      if (!Array.isArray(entries)) throw new Error('Invalid model catalog metadata')
      const ids = new Set<string>()
      for (const entry of entries) {
        const model = projectNativeCatalogModel(entry, id)
        if (ids.has(model.id)) throw new Error('Duplicate catalog model')
        ids.add(model.id); models.push(model)
      }
    }
    assertOpen()
    return catalogMetadata(providers, models)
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
