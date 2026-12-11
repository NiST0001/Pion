import { randomUUID } from 'node:crypto'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { NATIVE_P4_MODEL_OPERATIONS, nativeModelDisplayName, nativeModelText, nativeThinkingLevels, parseNativeP4ModelsArgs, type NativeP4AddProvider, type NativeP4ModelIdentity, type NativeP4ModelOption, type NativeP4ModelsSnapshot, type NativeP4Provider, type NativeP4SubagentSettings } from '../../../shared/desktop-protocol/native-p4-models'
import { validateSubagentSettings, type SubagentSettings } from '../../../shared/subagents'
import type { SubagentSettingsStore } from '../../../main/subagent-settings'
import { nativeBusinessPageFits, type NativeBusinessContext, type NativeBusinessDomain, type NativeBusinessWriteCompleted } from './types'
import type { NativeP4AuthController } from './auth'
import { nativeBusinessLane } from './registry'
import type { NativeP4AuthState, NativeP4DeviceCodeReveal } from '../../../shared/desktop-protocol/native-p4-auth'
import { adoptNativeCatalogMetadata, nativeCatalogLabel, type NativeModelCatalogMetadata } from './model-catalog'

/** Captured existing backend/client lease. Never adapt active-session setters here.
 * Every method checks the captured target/client and retains its original Promise.
 * SDK setters own model/auth validation and supported-thinking adjustment.
 * captureExisting returns null when the selected runtime is absent or retired.
 */
export interface NativeP4ModelsLease {
  readonly backendId: string
  assertCurrent(): void
  read(): Promise<{ models: NativeP4ModelOption[]; thinkingLevels: string[]; selected: NativeP4ModelIdentity | null; thinking: string | null }>
  setModel(model: NativeP4ModelIdentity): Promise<void>
  setThinking(level: string): Promise<void>
}
/** Composition-owned services only. readCatalog reuses credential-blind fixed-SDK
 * metadata; legacy readProviders/readSubagentModels read materialized snapshots.
 * No runtime factory, auth path, ensure, getAuth/listCredentials or
 * ProviderAuthService.list* on this path.
 * Visibility adapter uses ProviderVisibilityStore, never provider enable/logout.
 * Subagent settings use a field-group merge inside the serialized store slot.
 */
export interface NativeP4ModelsPorts {
  captureExisting(target: NativeConversationTarget, context: NativeBusinessContext): NativeP4ModelsLease | null
  /** Explicit Models reads only; the host owns the fixed-root reader lifecycle.
   * Its immutable DTO is reused; replacement adapters go through projection. */
  readCatalog?(): Promise<NativeModelCatalogMetadata | null>
  readProviders(): Promise<readonly NativeP4Provider[] | null>
  /** Bind the profile's existing ProviderVisibilityStore.filterModels. Optional
   * for non-session compositions; without a successful read no cards are shown. */
  filterVisibleModels?(models: NativeP4ModelOption[]): Promise<NativeP4ModelOption[]>
  readSubagentModels(): Promise<readonly { provider: string; id: string }[] | null>
  setProviderVisible(provider: string, visible: boolean, assertCurrent: () => void): Promise<void>
  /** Reuse Bridge.addModelProvider({...input, apiKey: ''}). Keys are subsequently
   * submitted through the existing global auth controller's secret channel. */
  addProvider?(input: NativeP4AddProvider, assertCurrent: () => void): Promise<void>
  subagents: Pick<SubagentSettingsStore, 'get'>
  setSubagentSettings(patch: NativeP4SubagentSettings | Pick<SubagentSettings, 'defaultModel' | 'defaultThinkingLevel'>, assertCurrent: () => void): Promise<SubagentSettings>
  /** One global controller per connection/document. No session selection ownership. */
  auth?: NativeP4AuthController
}
const cleanModel = (model: NativeP4ModelIdentity): NativeP4ModelIdentity => ({ provider: nativeModelText(model.provider, 128), id: nativeModelText(model.id), transport: nativeModelText(model.transport, 64) })
const modelKey = ({ provider, id, transport }: NativeP4ModelIdentity) => JSON.stringify([provider, id, transport])
type ModelPair = Pick<NativeP4ModelIdentity, 'provider' | 'id'>

/** Copy the materialized SDK tuples into the current snapshot. */
function projectSubagentModels(source: readonly ModelPair[] | undefined): ModelPair[] {
  if (source === undefined) return []
  if (!Array.isArray(source)) throw new Error('Invalid subagent models metadata')
  return source.map(model => ({ provider: nativeModelText(model.provider, 128), id: nativeModelText(model.id) }))
}

/** Catalog rows precede already-materialized runtime rows; deduplicate exact pairs. */
function subagentModelUnion(catalog: readonly ModelPair[] | undefined, materialized: readonly ModelPair[] | null): ModelPair[] {
  const models: ModelPair[] = []
  const seen = new Map<string, Set<string>>()
  for (const source of [catalog, materialized]) {
    if (!source) continue
    for (const { provider, id } of source) {
      const ids = seen.get(provider) ?? new Set<string>()
      if (ids.has(id)) continue
      ids.add(id); seen.set(provider, ids); models.push({ provider, id })
    }
  }
  return models
}

function projectProviders(catalog: NativeModelCatalogMetadata | null, saved: NativeP4Provider[] | null): NativeP4Provider[] {
  if (!saved) return []
  if (!catalog) return saved
  // Catalogue order (including duplicates) wins; the first saved row for an
  // exact ID supplies visibility. Append only the first saved-only row per ID.
  const remaining = new Map<string, NativeP4Provider>()
  for (const row of saved) if (!remaining.has(row.id)) remaining.set(row.id, row)
  const rows = catalog.providers.map(row => ({ ...row, visible: remaining.get(row.id)?.visible ?? true }))
  for (const row of rows) remaining.delete(row.id)
  return [...rows, ...remaining.values()]
}

export function createNativeP4ModelsDomain(ports: NativeP4ModelsPorts): NativeBusinessDomain {
  let retired = false
  // Retiring a page/owner does not release actual RPC or settings operations.
  const pending = new Map<string, Promise<unknown>>()
  const assertOpen = (context: NativeBusinessContext) => {
    if (retired) throw new Error('Models domain retired')
    context.assertCurrent()
  }
  async function optional<T>(read: () => Promise<T>, assertCurrent: () => void): Promise<T | null> {
    let value: T | null = null
    try { value = await read() } catch { /* Optional metadata stays unavailable. */ }
    assertCurrent()
    return value
  }
  const readCatalog = (assertCurrent: () => void) => optional(async () => {
    const raw = await ports.readCatalog?.()
    return raw ? adoptNativeCatalogMetadata(raw) : null
  }, assertCurrent)
  const readSubagentModels = (assertCurrent: () => void, catalog?: NativeModelCatalogMetadata | null) => optional(async () => {
    const source = await ports.readSubagentModels()
    // The host may return the exact same catalog array when no runtime is present.
    if (source === null || (catalog && source === catalog.models)) return null
    return projectSubagentModels(source)
  }, assertCurrent)
  type FullSnapshot = Omit<NativeP4ModelsSnapshot, 'pagination' | 'catalog'> & { catalog: NativeModelCatalogMetadata | null }
  let saved: { id: string; owner: number; target: string; value: FullSnapshot; catalogVisibleKeys: ReadonlySet<string> | null } | null = null
  function page(context: NativeBusinessContext, args: { snapshotId: string; provider: string | null; providerOffset: number; modelOffset: number }, source = saved): NativeP4ModelsSnapshot {
    assertOpen(context)
    if (!source || source.id !== args.snapshotId || source.owner !== context.ownerId || source.target !== JSON.stringify(context.target)) throw new Error('Models page owner retired')
    const full = source.value
    if (args.provider !== null && !full.providers.some(provider => provider.id === args.provider)) throw new Error('Models page provider unavailable')
    const filter = <T extends { provider: string }>(items: readonly T[]): readonly T[] => args.provider === null ? items : items.filter(item => item.provider === args.provider)
    const catalogModels = filter(full.catalog?.models ?? [])
    const models = filter(full.models), subagentModels = filter(full.subagentModels)
    const modelTotal = Math.max(catalogModels.length, models.length, subagentModels.length)
    if ((args.providerOffset !== 0 && args.providerOffset >= full.providers.length) || (args.modelOffset !== 0 && args.modelOffset >= modelTotal)) throw new Error('Models page outside snapshot')
    // A shared accepted stride keeps all three independently ordered model arrays
    // on the same cursor. Test the actual G1 projection, including its envelope;
    // identities are carried whole and the transport limits remain unchanged.
    const catalogRows = catalogModels.slice(args.modelOffset)
    const catalogPage = full.availability === 'available' ? catalogRows : catalogRows.map(model => ({ ...model,
      visible: source.catalogVisibleKeys?.has(modelKey(model)) ?? false }))
    for (let pageSize = Math.max(1, full.providers.length - args.providerOffset, modelTotal - args.modelOffset);; pageSize = Math.max(1, Math.floor(pageSize / 2))) {
      const take = <T>(items: readonly T[], offset: number): T[] => items.slice(offset, offset + pageSize)
      const providers = take(full.providers, args.providerOffset)
      const result: NativeP4ModelsSnapshot = { ...full, providers, models: take(models, args.modelOffset), subagentModels: take(subagentModels, args.modelOffset),
        catalog: full.catalog ? { ...full.catalog, providers: providers.map(({ id, name }) => ({ id, name, configured: 'unknown' })),
          models: catalogPage.slice(0, pageSize) } : null,
        pagination: { ...args, providerTotal: full.providers.length, modelTotal, catalogModelTotal: catalogModels.length, runtimeModelTotal: models.length, subagentModelTotal: subagentModels.length, pageSize } }
      try {
        if (!nativeBusinessPageFits(context, 'models', 'setProviderVisible', result)) throw new Error('Models page exceeds G1 frame')
        return result
      } catch (error) { if (pageSize === 1) throw error }
    }
    throw new Error('Models metadata exceeds display budget')
  }
  function preservePage(context: NativeBusinessContext, refreshed: NativeP4ModelsSnapshot, cursor: Parameters<typeof page>[1]): NativeP4ModelsSnapshot {
    const full = saved!.value
    const provider = cursor.provider === null || full.providers.some(item => item.id === cursor.provider) ? cursor.provider : null
    const providerOffset = cursor.providerOffset < full.providers.length ? cursor.providerOffset : 0
    const count = (items: readonly { provider: string }[]) => provider === null ? items.length : items.filter(item => item.provider === provider).length
    const total = Math.max(count(full.models), count(full.catalog?.models ?? []), count(full.subagentModels))
    return page(context, { snapshotId: refreshed.pagination.snapshotId, provider, providerOffset, modelOffset: cursor.modelOffset < total ? cursor.modelOffset : 0 })
  }
  async function snapshot(context: NativeBusinessContext, lease: NativeP4ModelsLease | null): Promise<NativeP4ModelsSnapshot> {
    // Materialize only the captured existing client before consulting its public cache.
    const runtime = lease ? await lease.read() : null; assertOpen(context); lease?.assertCurrent()
    const thinkingLevels = nativeThinkingLevels(runtime?.thinkingLevels)
    // Optional settings/catalog failures belong to their own unavailable state.
    // Recheck ownership outside the catch so retirement still rejects the response.
    const assertCurrent = () => { assertOpen(context); lease?.assertCurrent() }
    const [catalog, providerSnapshot, subagents] = await Promise.all([
      readCatalog(assertCurrent),
      optional(async () => (await ports.readProviders())?.map(p => {
        if (typeof p.visible !== 'boolean' || (typeof p.configured !== 'boolean' && p.configured !== 'unknown')) throw new Error('Invalid provider metadata')
        return { id: nativeModelText(p.id, 128), name: nativeCatalogLabel(p.name), visible: p.visible, configured: p.configured }
      }) ?? null, assertCurrent),
      optional(async () => validateSubagentSettings(await ports.subagents.get()), assertCurrent)
    ])
    const providers = projectProviders(catalog, providerSnapshot)
    const subagentSnapshot = await readSubagentModels(assertCurrent, catalog)
    // Keep SDK order, multiplicity and authority. The profile filter only
    // decorates card visibility; neither the catalog nor provider labels can
    // substitute for it. Names are optional metadata from the captured SDK.
    const runtimeModels = (runtime?.models ?? []).map(m => {
      const name = nativeModelDisplayName(m.name)
      return { ...cleanModel(m), ...(name === undefined ? {} : { name }), reasoning: m.reasoning === true }
    })
    const cardModels = runtime ? runtimeModels : catalog?.models ?? []
    const visibleKeys = cardModels.length && ports.filterVisibleModels ? await optional(async () => {
      const shown = await ports.filterVisibleModels!(runtime ? runtimeModels.map(model => ({ ...model })) : [...cardModels])
      if (!Array.isArray(shown)) throw new Error('Invalid visible models metadata')
      return new Set(shown.map(model => modelKey(cleanModel(model))))
    }, assertCurrent) : null
    const value: FullSnapshot = {
      availability: runtime ? 'available' : 'unavailable', backendId: lease ? nativeModelText(lease.backendId) : null,
      catalogAvailability: catalog ? 'available' : 'unavailable', catalog,
      providersAvailability: providerSnapshot !== null ? 'available' : 'unavailable',
      subagentModelsAvailability: catalog || subagentSnapshot !== null ? 'available' : 'unavailable',
      providers,
      models: runtimeModels.map(model => ({ ...model, visible: visibleKeys?.has(modelKey(model)) ?? false })),
      subagentModels: subagentModelUnion(catalog?.models, subagentSnapshot),
      thinkingLevels,
      selected: runtime?.selected ? cleanModel(runtime.selected) : null, thinking: runtime?.thinking ? nativeModelText(runtime.thinking, 64) : null,
      // Global challenges never enter a session-scoped model snapshot.
      subagents, authentication: ports.auth ? 'available' : 'unsupported'
    }
    const next = { id: randomUUID(), owner: context.ownerId, target: JSON.stringify(context.target), value,
      catalogVisibleKeys: runtime ? null : visibleKeys }
    const first = page(context, { snapshotId: next.id, provider: null, providerOffset: 0, modelOffset: 0 }, next)
    saved = next
    return first
  }
  async function run(operation: string, raw: unknown, context: NativeBusinessContext, committed: () => void): Promise<NativeP4ModelsSnapshot | NativeP4AuthState | NativeP4DeviceCodeReveal | SubagentSettings | NativeBusinessWriteCompleted> {
    assertOpen(context)
    const args = parseNativeP4ModelsArgs(operation, raw)
    // Dispatch before capturing a session/backend: auth belongs to the global owner.
    if (['login', 'logout', 'cancelAuth', 'authState', 'prepareAuth', 'replyAuth', 'openAuthUrl'].includes(operation)) {
      if (context.target !== null) throw new Error('Global authentication scope required')
      if (operation === 'authState' && typeof args.deviceCodeId === 'string') {
        if (!ports.auth) throw new Error('Native provider authentication unsupported')
        return ports.auth.revealDeviceCode(args.operationId as string, args.deviceCodeId)
      }
      if (!ports.auth) {
        if (operation === 'authState') return {
          availability: 'unsupported', scope: 'global', operationId: null, provider: null, authType: null,
          phase: 'idle', actualPending: false, message: '原生认证组合端口尚未提供',
          challenge: null, links: [], openUrlAvailability: 'unsupported'
        }
        throw new Error('Native provider authentication unsupported')
      }
      if (operation === 'authState') return ports.auth.read()
      if (operation === 'prepareAuth') return ports.auth.prepare()
      if (operation === 'login') return ports.auth.begin(operation, args.provider as string, args.authType as 'api_key' | 'oauth')
      if (operation === 'logout') return ports.auth.begin(operation, args.provider as string, 'oauth')
      if (operation === 'cancelAuth') return ports.auth.cancel(args.operationId as string)
      if (operation === 'replyAuth') return ports.auth.reply(args.operationId as string, args.requestId as string, args.value as string)
      return ports.auth.openUrl(args.operationId as string, args.linkId as string)
    }
    // Ordinary pagination is immutable and IO-free. Only the explicit command
    // intent may refresh the existing runtime; it never ensures/starts a client.
    if (operation === 'pageSnapshot') {
      const cursor = { snapshotId: args.snapshotId as string, provider: args.provider as string | null, providerOffset: args.providerOffset as number, modelOffset: args.modelOffset as number }
      const source = page(context, cursor)
      if (args.runtimeActual !== true) return source
      const lease = context.target ? ports.captureExisting(context.target, context) : null
      const refreshed = await snapshot(context, lease); assertOpen(context); lease?.assertCurrent()
      return preservePage(context, refreshed, cursor)
    }
    if (operation === 'setProviderVisible' && Object.hasOwn(args, 'snapshotId')) {
      if (context.target !== null) throw new Error('Global provider visibility scope required')
      const cursor = { snapshotId: args.snapshotId as string, provider: null, providerOffset: args.providerOffset as number, modelOffset: 0 }
      // Authorize only the provider rows of the original global page.
      if (!page(context, cursor).providers.some(provider => provider.id === args.provider)) throw new Error('Provider unavailable on snapshot page')
      const source = saved!
      const assertCurrent = () => assertOpen(context)
      await ports.setProviderVisible(args.provider as string, args.visible as boolean, assertCurrent); committed(); assertCurrent()
      // The successful original Store write updates this captured public snapshot.
      // No second catalogue/runtime construction is needed for a display toggle.
      const provider = args.provider as string, visible = args.visible as boolean
      const keys = new Set(source.catalogVisibleKeys ?? [])
      for (const model of source.value.catalog?.models ?? []) if (model.provider === provider) {
        if (visible) keys.add(modelKey(model)); else keys.delete(modelKey(model))
      }
      const next = { ...source, id: randomUUID(), catalogVisibleKeys: keys, value: { ...source.value,
        providers: source.value.providers.map(row => row.id === provider ? { ...row, visible } : row),
        models: source.value.models.map(row => row.provider === provider ? { ...row, visible } : row) } }
      const first = page(context, { snapshotId: next.id, provider: null, providerOffset: 0, modelOffset: 0 }, next)
      saved = next
      return first
    }
    if (operation === 'addProvider') {
      if (context.target !== null) throw new Error('Global provider configuration scope required')
      if (!ports.addProvider) throw new Error('Native provider configuration unsupported')
      const assertCurrent = () => assertOpen(context)
      await ports.addProvider(args as unknown as NativeP4AddProvider, assertCurrent); committed(); assertCurrent()
      // Explicit configuration writes may invalidate the host's cold catalogue.
      // This read uses only metadata and never prepares authentication.
      return snapshot(context, null)
    }
    if (operation === 'setSubagentSettings') {
      const patch = args as NativeP4SubagentSettings
      const assertCurrent = () => assertOpen(context)
      const written = await ports.setSubagentSettings(patch, assertCurrent); committed()
      const receipt = validateSubagentSettings(written); assertCurrent()
      // Catalog pages remain unchanged; their settings reflect the confirmed write.
      if (saved) saved.value = { ...saved.value, subagents: receipt }
      return receipt
    }
    const lease = context.target ? ports.captureExisting(context.target, context) : null
    const assertCurrent = () => { assertOpen(context); lease?.assertCurrent() }
    assertCurrent()
    if (operation === 'snapshot') return snapshot(context, lease)
    if (operation === 'resolveCommand') {
      // The visible metadata page is never a runtime catalogue. Resolve only from
      // the captured client's full metadata, then use its original typed setter.
      const cursor = { snapshotId: args.snapshotId as string, provider: args.provider as string | null, providerOffset: args.providerOffset as number, modelOffset: args.modelOffset as number }
      const source = page(context, cursor)
      if (!lease || lease.backendId !== args.backendId || source.backendId !== lease.backendId || source.availability !== 'available') throw new Error('Models backend unavailable; command not applied')
      const metadata = await lease.read(); assertCurrent()
      const argument = args.arg as string
      if (args.kind === 'models') {
        // Either spelling can collide: both provider and id may contain slashes.
        const choices = metadata.models.filter(({ provider, id }) => argument === `${provider}/${id}` || argument === id)
        if (choices.length !== 1) throw new Error('Exact model unavailable or ambiguous; command not applied')
        const choice = cleanModel(choices[0])
        // Transport comes solely from the exact runtime row, never command text.
        await lease.setModel(choice)
      } else {
        if (!nativeThinkingLevels(metadata.thinkingLevels).includes(argument)) throw new Error('Thinking level unavailable')
        await lease.setThinking(argument)
      }
      committed(); assertCurrent()
      const refreshed = await snapshot(context, lease); assertCurrent()
      // Keep the resident page/filter when its bounds still exist. Metadata changes
      // may invalidate the previous offset, in which case expose the new first page.
      return preservePage(context, refreshed, cursor)
    }
    if (operation === 'setModel' || operation === 'setThinking') {
      if (!lease || lease.backendId !== args.backendId) throw new Error('Models backend unavailable')
      if (operation === 'setModel') {
        await lease.setModel(cleanModel(args as unknown as NativeP4ModelIdentity))
      } else {
        await lease.setThinking(args.level as string)
      }
      committed(); assertCurrent()
    } else if (operation === 'setProviderVisible') {
      await ports.setProviderVisible(args.provider as string, args.visible as boolean, assertCurrent); committed(); assertCurrent()
    } else if (operation === 'setSubagentDefaults') {
      const model = args.model as SubagentSettings['defaultModel']
      if (model) {
        const [available, catalog] = await Promise.all([readSubagentModels(assertCurrent), readCatalog(assertCurrent)])
        const matches = (item: ModelPair) => item.provider === model.provider && item.id === model.id
        if (!catalog?.models.some(matches) && !available?.some(matches)) throw new Error('Subagent model unavailable')
      }
      const patch = { defaultModel: model, defaultThinkingLevel: args.thinking as SubagentSettings['defaultThinkingLevel'] }
      assertCurrent()
      const written = await ports.setSubagentSettings(patch, assertCurrent); committed()
      const receipt = validateSubagentSettings(written); assertCurrent()
      const refreshed = await snapshot(context, lease); assertCurrent()
      // The confirmed store write remains authoritative through optional refresh failures.
      if (saved) saved.value = { ...saved.value, subagents: receipt }
      return { ...refreshed, subagents: receipt }
    }
    return snapshot(context, lease)
  }
  return {
    domain: 'models', operations: NATIVE_P4_MODEL_OPERATIONS, parse: parseNativeP4ModelsArgs,
    execute(operation, args, context) {
      assertOpen(context)
      const lane = nativeBusinessLane('models', operation, context.target)
      if (pending.has(lane)) throw new Error('Models operation pending')
      // Publish pending before any injected service can re-enter this domain.
      let completed = false
      const work = Promise.resolve().then(() => run(operation, args, context, () => { completed = true })).catch(error => {
        if (completed) return { operationCompleted: true as const }
        throw error
      })
      pending.set(lane, work)
      const release = () => { if (pending.get(lane) === work) pending.delete(lane) }
      void work.then(release, release)
      return work
    },
    retire() { retired = true; saved = null; ports.auth?.retire() },
    async shutdown() {
      retired = true; saved = null
      ports.auth?.retire()
      await Promise.all([...pending.values()].map(work => work.catch(() => undefined)).concat([ports.auth?.shutdown() ?? Promise.resolve()]))
    }
  }
}
