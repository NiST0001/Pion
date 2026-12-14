import { randomUUID } from 'node:crypto'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { NATIVE_P4_MODEL_OPERATIONS, nativeModelDisplayName, nativeModelText, nativeThinkingLevels, parseNativeP4ModelsArgs, type NativeP4AddProvider, type NativeP4ModelIdentity, type NativeP4ModelOption, type NativeP4ModelsSnapshot, type NativeP4Provider, type NativeP4SubagentSettings } from '../../../shared/desktop-protocol/native-p4-models'
import { validateSubagentSettings, type SubagentSettings } from '../../../shared/subagents'
import type { SubagentSettingsStore } from '../../../main/subagent-settings'
import { nativeBusinessPageBudget, type NativeBusinessContext, type NativeBusinessDomain, type NativeBusinessWriteCompleted } from './types'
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
  readProviders(catalog: NativeModelCatalogMetadata | null, runtime: readonly ModelPair[] | null): Promise<readonly NativeP4Provider[] | null>
  /** Bind the profile's existing ProviderVisibilityStore.filterModels. Optional
   * for non-session compositions; without a successful read no cards are shown. */
  filterVisibleModels?(models: NativeP4ModelOption[]): Promise<NativeP4ModelOption[]>
  readSubagentModels(): Promise<readonly { provider: string; id: string }[] | null>
  setProviderVisible(provider: string, visible: boolean, assertCurrent: () => void): Promise<void>
  setProviderVisibility?(changes: ReadonlyMap<string, boolean>, assertCurrent: () => void): Promise<void>
  configuredProviders?(): Promise<ReadonlySet<string>>
  /** Reuse Bridge.addModelProvider({...input, apiKey: ''}). Keys are subsequently
   * submitted through the existing global auth controller's secret channel. */
  addProvider?(input: NativeP4AddProvider, assertCurrent: () => void): Promise<void>
  subagents: Pick<SubagentSettingsStore, 'get'>
  setSubagentSettings(patch: NativeP4SubagentSettings | Pick<SubagentSettings, 'defaultModel' | 'defaultThinkingLevel'>, assertCurrent: () => void): Promise<SubagentSettings>
  /** One global controller per connection/document. No session selection ownership. */
  auth?: NativeP4AuthController
}
const cleanModel = (model: NativeP4ModelIdentity): NativeP4ModelIdentity => ({ provider: nativeModelText(model.provider), id: nativeModelText(model.id), transport: nativeModelText(model.transport) })
const modelKey = ({ provider, id, transport }: NativeP4ModelIdentity) => JSON.stringify([provider, id, transport])
type ModelPair = Pick<NativeP4ModelIdentity, 'provider' | 'id'>

/** Copy the materialized SDK tuples into the current snapshot. */
function projectSubagentModels(source: readonly ModelPair[] | undefined): ModelPair[] {
  if (source === undefined) return []
  if (!Array.isArray(source)) throw new Error('Invalid subagent models metadata')
  return Array.from(source, model => ({ provider: nativeModelText(model.provider), id: nativeModelText(model.id) }))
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
  async function optional<T>(read: () => Promise<T>): Promise<T | null> {
    try { return await read() } catch { return null }
  }
  const readCatalog = () => optional(async () => {
    const raw = await ports.readCatalog?.()
    return raw ? adoptNativeCatalogMetadata(raw) : null
  })
  const readSubagentModels = () => optional(async () => {
    const source = await ports.readSubagentModels()
    return source === null ? null : projectSubagentModels(source)
  })
  type FullSnapshot = Omit<NativeP4ModelsSnapshot, 'pagination' | 'catalog'> & { catalog: NativeModelCatalogMetadata | null }
  type Cursor = Pick<NativeP4ModelsSnapshot['pagination'], 'snapshotId' | 'provider' | 'providerOffset' | 'modelOffset'>
  function rowsFor(full: FullSnapshot, provider: string | null) {
    const filter = <T extends { provider: string }>(items: readonly T[]) => provider === null ? items : items.filter(item => item.provider === provider)
    const catalogModels = filter(full.catalog?.models ?? [])
    const models = filter(full.models), subagentModels = filter(full.subagentModels)
    return { provider, catalogModels, models, subagentModels, modelTotal: Math.max(catalogModels.length, models.length, subagentModels.length) }
  }
  type Snapshot = { id: string; owner: number; target: string; value: FullSnapshot; catalogVisibleKeys: ReadonlySet<string> | null; rows?: ReturnType<typeof rowsFor> }
  // The settings grid and the conversation picker can both be mounted.
  // Paging or refreshing one must not retire the other's displayed cursor.
  const saved = new Map<'settings' | 'conversation', Snapshot>()
  const slot = (context: NativeBusinessContext) => context.target === null ? 'settings' : 'conversation'

  // Validate an old cursor without materializing its display page. Only a fresh
  // snapshot may rebase a removed filter or out-of-range offset.
  function select(context: NativeBusinessContext, cursor: Cursor, fresh?: Snapshot) {
    assertOpen(context)
    const source = fresh ?? saved.get(slot(context))
    if (!source || (!fresh && source.id !== cursor.snapshotId) || source.owner !== context.ownerId || source.target !== JSON.stringify(context.target)) throw new Error('Models page owner retired')
    const full = source.value
    let { provider, providerOffset, modelOffset } = cursor
    if (source.rows?.provider !== provider) {
      if (provider !== null && !full.providers.some(row => row.id === provider)) {
        if (!fresh) throw new Error('Models page provider unavailable')
        provider = null
      }
      source.rows = rowsFor(full, provider)
    }
    const { modelTotal } = source.rows
    if (fresh) {
      if (providerOffset >= full.providers.length) providerOffset = 0
      if (modelOffset >= modelTotal) modelOffset = 0
    } else if ((providerOffset !== 0 && providerOffset >= full.providers.length) || (modelOffset !== 0 && modelOffset >= modelTotal)) {
      throw new Error('Models page outside snapshot')
    }
    return { source, args: { snapshotId: source.id, provider, providerOffset, modelOffset }, rows: source.rows }
  }
  function page(context: NativeBusinessContext, { source, args, rows }: ReturnType<typeof select>): NativeP4ModelsSnapshot {
    const full = source.value
    const { catalogModels, models, subagentModels, modelTotal } = rows
    // One stride across all arrays. Reserve the widest cursor, then project
    // and charge only the current page, even for a very large cold catalog.
    const limit = Math.max(1, full.providers.length - args.providerOffset, modelTotal - args.modelOffset)
    const result: NativeP4ModelsSnapshot = { ...full, providers: [], models: [], subagentModels: [],
      catalog: full.catalog ? { ...full.catalog, providers: [], models: [] } : null,
      pagination: { ...args, providerTotal: full.providers.length, modelTotal, catalogModelTotal: catalogModels.length,
        runtimeModelTotal: models.length, subagentModelTotal: subagentModels.length, pageSize: limit } }
    const admit = nativeBusinessPageBudget(context, 'models', 'setProviderVisible', result)
    for (let i = 0; i < limit; i++) {
      const provider = full.providers[args.providerOffset + i]
      const label = result.catalog && provider ? { id: provider.id, name: provider.name, configured: 'unknown' as const } : undefined
      const offset = args.modelOffset + i
      const model = models[offset], subagent = subagentModels[offset], cold = catalogModels[offset]
      const card = cold && full.availability !== 'available'
        ? { ...cold, visible: source.catalogVisibleKeys?.has(modelKey(cold)) ?? false } : cold
      if (!admit(i, provider, label, card, model, subagent)) break
      if (provider) result.providers.push(provider)
      if (label) result.catalog!.providers.push(label)
      if (card) result.catalog!.models.push(card)
      if (model) result.models.push(model)
      if (subagent) result.subagentModels.push(subagent)
      result.pagination.pageSize = i + 1
    }
    return result
  }
  function publish(context: NativeBusinessContext, next: Snapshot, cursor?: Cursor) {
    const selection = select(context, cursor ?? { snapshotId: next.id, provider: null, providerOffset: 0, modelOffset: 0 }, next)
    const result = page(context, selection)
    saved.set(slot(context), next)
    return result
  }
  async function snapshot(context: NativeBusinessContext, lease: NativeP4ModelsLease | null, cursor?: Cursor): Promise<NativeP4ModelsSnapshot> {
    // Materialize only the captured existing client before consulting its public cache.
    const runtime = lease ? await lease.read() : null; assertOpen(context); lease?.assertCurrent()
    const thinkingLevels = nativeThinkingLevels(runtime?.thinkingLevels)
    // Optional settings/catalog failures belong to their own unavailable state.
    // Recheck ownership outside the catch so retirement still rejects the response.
    const assertCurrent = () => { assertOpen(context); lease?.assertCurrent() }
    // Join the actual reads before retiring this snapshot. Provider rows and
    // subagent choices use these same facts, even across concurrent selections.
    const [catalog, subagentSnapshot, subagents] = await Promise.all([
      readCatalog(), readSubagentModels(),
      optional(async () => validateSubagentSettings(await ports.subagents.get()))
    ])
    assertCurrent()
    const providerSnapshot = await optional(async () => (await ports.readProviders(catalog, subagentSnapshot))?.map(p => {
      if (typeof p.visible !== 'boolean' || (typeof p.configured !== 'boolean' && p.configured !== 'unknown')) throw new Error('Invalid provider metadata')
      return { id: nativeModelText(p.id), name: nativeCatalogLabel(p.name), visible: p.visible, configured: p.configured }
    }) ?? null)
    assertCurrent()
    const providers = projectProviders(catalog, providerSnapshot)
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
    }) : null
    assertCurrent()
    const value: FullSnapshot = {
      availability: runtime ? 'available' : 'unavailable', backendId: lease ? nativeModelText(lease.backendId) : null,
      catalogAvailability: catalog ? 'available' : 'unavailable', catalog,
      providersAvailability: providerSnapshot !== null ? 'available' : 'unavailable',
      subagentModelsAvailability: catalog || subagentSnapshot !== null ? 'available' : 'unavailable',
      providers,
      models: runtimeModels.map(model => ({ ...model, visible: visibleKeys?.has(modelKey(model)) ?? false })),
      subagentModels: subagentModelUnion(catalog?.models, subagentSnapshot),
      thinkingLevels,
      selected: runtime?.selected ? cleanModel(runtime.selected) : null, thinking: runtime?.thinking ? nativeModelText(runtime.thinking) : null,
      // Global challenges never enter a session-scoped model snapshot.
      subagents, authentication: ports.auth ? 'available' : 'unsupported'
    }
    const next = { id: randomUUID(), owner: context.ownerId, target: JSON.stringify(context.target), value,
      catalogVisibleKeys: runtime ? null : visibleKeys }
    return publish(context, next, cursor)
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
      const selection = select(context, cursor)
      if (args.runtimeActual !== true) return page(context, selection)
      const lease = context.target ? ports.captureExisting(context.target, context) : null
      return snapshot(context, lease, cursor)
    }
    if (operation === 'setProviderVisible' && Object.hasOwn(args, 'snapshotId')) {
      if (context.target !== null) throw new Error('Global provider visibility scope required')
      const cursor = { snapshotId: args.snapshotId as string, provider: null, providerOffset: args.preset ? 0 : args.providerOffset as number, modelOffset: 0 }
      const selection = select(context, cursor)
      const { source } = selection
      const assertCurrent = () => assertOpen(context)
      const changes = new Map<string, boolean>()
      if (args.preset) {
        if (!ports.setProviderVisibility || source.value.providersAvailability !== 'available') throw new Error('Provider visibility unavailable')
        const configured = args.preset === 'configured' ? await ports.configuredProviders?.() : undefined
        if (args.preset === 'configured' && !configured) throw new Error('Provider configuration unavailable')
        assertCurrent()
        for (const { id } of source.value.providers) changes.set(id, configured?.has(id) ?? args.preset === 'all')
        await ports.setProviderVisibility(changes, assertCurrent)
      } else {
        if (!page(context, selection).providers.some(provider => provider.id === args.provider)) throw new Error('Provider unavailable on snapshot page')
        changes.set(args.provider as string, args.visible as boolean)
        await ports.setProviderVisible(args.provider as string, args.visible as boolean, assertCurrent)
      }
      committed(); assertCurrent()
      const keys = new Set(source.catalogVisibleKeys ?? [])
      for (const model of source.value.catalog?.models ?? []) {
        const visible = changes.get(model.provider)
        if (visible === undefined) continue
        if (visible) keys.add(modelKey(model)); else keys.delete(modelKey(model))
      }
      const next = { ...source, rows: undefined, id: randomUUID(), catalogVisibleKeys: keys, value: { ...source.value,
        providers: source.value.providers.map(row => ({ ...row, visible: changes.get(row.id) ?? row.visible,
          configured: args.preset === 'configured' ? changes.get(row.id)! : row.configured })),
        models: source.value.models.map(row => ({ ...row, visible: changes.get(row.provider) ?? row.visible })) } }
      return publish(context, next)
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
      for (const page of saved.values()) page.value = { ...page.value, subagents: receipt }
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
      const { value } = select(context, cursor).source
      if (!lease || lease.backendId !== args.backendId || value.backendId !== lease.backendId || value.availability !== 'available') throw new Error('Models backend unavailable; command not applied')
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
      return snapshot(context, lease, cursor)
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
        const [available, catalog] = await Promise.all([readSubagentModels(), readCatalog()])
        assertCurrent()
        const matches = (item: ModelPair) => item.provider === model.provider && item.id === model.id
        if (!catalog?.models.some(matches) && !available?.some(matches)) throw new Error('Subagent model unavailable')
      }
      const patch = { defaultModel: model, defaultThinkingLevel: args.thinking as SubagentSettings['defaultThinkingLevel'] }
      assertCurrent()
      const written = await ports.setSubagentSettings(patch, assertCurrent); committed()
      const receipt = validateSubagentSettings(written); assertCurrent()
      const refreshed = await snapshot(context, lease); assertCurrent()
      // The confirmed store write remains authoritative through optional refresh failures.
      for (const page of saved.values()) page.value = { ...page.value, subagents: receipt }
      return { ...refreshed, subagents: receipt }
    }
    return snapshot(context, lease)
  }
  return {
    domain: 'models', operations: NATIVE_P4_MODEL_OPERATIONS,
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
    retire() { retired = true; saved.clear(); ports.auth?.retire() },
    async shutdown() {
      retired = true; saved.clear()
      ports.auth?.retire()
      await Promise.all([...pending.values()].map(work => work.catch(() => undefined)).concat([ports.auth?.shutdown() ?? Promise.resolve()]))
    }
  }
}
