import { randomUUID } from 'node:crypto'
import { isOfficialPluginUrl, normalizePackageSource, type PluginManager } from '../../../main/plugin-manager'
import type { PluginCatalogItem } from '../../../shared/types'
import { NATIVE_P5_PLUGIN_OPERATIONS, parseNativePluginInput,
  type NativePluginOperation, type NativePluginOperations, type NativePluginResponse,
  type NativePluginScope, type NativePluginItem, type NativePluginPage,
  type NativePluginMutation, type NativePluginSnapshot, type NativePluginCollectionState } from '../../../shared/desktop-protocol/native-p5-plugins'
import type { NativeBusinessContext, NativeBusinessDomain } from './types'

export interface NativeP5PluginsPorts {
  manager: Pick<PluginManager, 'getCatalog' | 'getCachedCatalog' | 'getInstalled' | 'install' | 'uninstall'>
  /** Explicit composition owner; checked again inside manager's mutation lane. */
  ownerGuard(): void
  /** Lazy, opaque scope. It must capture the same manager's fixed user-level root. */
  scope?: NativePluginScope
  getScope?: () => NativePluginScope
  mutationAvailable: boolean
  opener?: (url: string, assertCurrent: () => void) => Promise<void>
  resourcesChanged?: () => void | Promise<void>
}
interface Collection { id: string; items: PluginCatalogItem[] }
interface Catalog extends Collection {
  selection?: { query: string; filter: string; installed: NativePluginCollectionState; items: PluginCatalogItem[] }
}
function error(code: string): Error { return new Error(`plugins.${code}`) }

// Optional installed-page identity is accepted here while older callers retain
// the two-field first-page form. Every paginated UI request carries this receipt.
function parseInput(operation: NativePluginOperation, input: unknown) {
  if (operation === 'installed' && input && typeof input === 'object' && !Array.isArray(input)
    && Object.hasOwn(input, 'snapshotId')) {
    const { snapshotId, ...page } = input as Record<string, unknown>
    const parsed = parseNativePluginInput('installed', page)
    if (snapshotId !== null && (typeof snapshotId !== 'string' || !snapshotId)) throw error('invalid-input')
    return { ...parsed, snapshotId }
  }
  return parseNativePluginInput(operation, input)
}

/** Global domain, single composition manager. No constructor I/O and no automatic fetching/retry. */
export function createNativeP5PluginsDomain(ports: NativeP5PluginsPorts): NativeBusinessDomain {
  let retired = false
  let scope: NativePluginScope | null = ports.scope
    ? { kind: 'agent-user', id: ports.scope.id, label: ports.scope.label } : null
  let catalog: Catalog | null = null
  let installed: Collection | null = null
  let installedSources = new Set<string>()
  let catalogState: NativePluginCollectionState = { state: 'unloaded', id: null, total: 0, stale: false }
  let installedState: NativePluginCollectionState = { state: 'unknown', id: null, total: 0 }
  let mutation: Promise<NativePluginMutation> | null = null
  let mutationOperationId: string | null = null
  let catalogPending: Promise<void> | null = null
  let installedPending: Promise<void> | null = null
  const operations = new Map<string, NativePluginMutation>()
  const pending = new Set<Promise<unknown>>()
  function track<T>(promise: Promise<T>): Promise<T> {
    pending.add(promise)
    void promise.then(() => pending.delete(promise), () => pending.delete(promise))
    return promise
  }
  function live(context: NativeBusinessContext): void {
    if (retired || context.target !== null) throw error('retired-or-target')
    context.assertCurrent(); ports.ownerGuard()
  }
  function getScope(): NativePluginScope {
    const next = ports.getScope?.() ?? ports.scope
    if (!next || next.kind !== 'agent-user' || typeof next.id !== 'string' || !next.id || !next.label) throw error('unavailable')
    if (scope && scope.id !== next.id) throw error('scope-changed')
    scope ??= { kind: 'agent-user', id: next.id, label: next.label }
    return { ...scope }
  }
  function summary(): NativePluginSnapshot {
    const cached = ports.manager.getCachedCatalog()
    // Optional handoff from the same manager's existing success cache, without refetch or root I/O.
    if (!catalog && catalogState.state === 'unloaded' && cached) {
      try {
        cached.items.forEach(project)
        catalog = { id: randomUUID(), items: cached.items.map(v => ({ ...v })) }
        catalogState = { state: 'ready', id: catalog.id, total: catalog.items.length, stale: cached.stale }
      } catch { catalogState = { state: 'error', id: null, total: 0, stale: false, errorCode: 'plugins.invalid-cache' } }
    }
    const mutationState = mutation ? 'pending' : 'idle'
    return { kind: 'snapshot', scope: scope ? { ...scope } : null,
      catalogState: { ...catalogState, stale: catalogState.stale || cached?.stale || false },
      installedState: { ...installedState }, mutationState, mutationOperationId,
      available: { catalog: !retired, installed: !retired && !!(ports.scope || ports.getScope),
        mutation: !retired && ports.mutationAvailable && !!(ports.scope || ports.getScope) && mutationState === 'idle',
        open: !retired && !!ports.opener } }
  }
  function project(item: PluginCatalogItem): NativePluginItem {
    // Package normalization and link kinds come from the existing manager.
    if (normalizePackageSource(item.source) !== item.source
      || item.packageUrl && !isOfficialPluginUrl(item.packageUrl, 'package')
      || item.npmUrl && !isOfficialPluginUrl(item.npmUrl, 'npm')) throw error('invalid-data')
    return { name: item.name, description: item.description, type: item.type,
      source: item.source, packageUrl: item.packageUrl,
      ...(item.npmUrl ? { npmUrl: item.npmUrl } : {}),
      ...(Number.isSafeInteger(item.downloads) && Number(item.downloads) >= 0 ? { downloads: item.downloads } : {}),
      installed: installedState.state === 'ready' && installed ? installedSources.has(item.source) : null }
  }
  function page(collection: 'catalog' | 'installed', data: Collection, items: PluginCatalogItem[], offset: number, limit: number): NativePluginPage {
    return { kind: 'page', collection, snapshotId: data.id, total: items.length, offset,
      items: items.slice(offset, offset + limit).map(project) }
  }
  function loadCatalog(refresh: boolean): Promise<void> {
    if (catalogPending) return catalogPending
    const task = (async () => {
      try {
        const items = await ports.manager.getCatalog(refresh)
        if (retired) return
        // Validate before adopting a success; preserve previous collection on failure.
        items.forEach(project)
        catalog = { id: randomUUID(), items: items.map(v => ({ ...v })) }
        catalogState = { state: 'ready', id: catalog.id, total: items.length, stale: false }
      } catch {
        catalogState = { state: 'error', id: catalog?.id ?? null, total: catalog?.items.length ?? 0,
          stale: !!catalog, errorCode: 'plugins.catalog-failed' }
      }
    })().finally(() => { if (catalogPending === task) catalogPending = null })
    catalogPending = task
    return task
  }
  function loadInstalled(): Promise<void> {
    if (installedPending) return installedPending
    const task = (async () => {
      getScope()
      try {
        const sources = await ports.manager.getInstalled()
        const items = sources.map(source => {
          if (normalizePackageSource(source) !== source) throw error('invalid-source')
          return { name: source, description: '', type: 'package', source, packageUrl: '' }
        })
        if (retired) return
        installed = { id: randomUUID(), items }
        installedSources = new Set(items.map(item => item.source))
        installedState = { state: 'ready', id: installed.id, total: items.length }
        // Installed badges belong to this exact successful read.
        if (catalog) { catalog.id = randomUUID(); catalogState.id = catalog.id }
      } catch {
        installedState = { state: 'error', id: installed?.id ?? null, total: installed?.items.length ?? 0,
          errorCode: 'plugins.installed-failed' }
      }
    })().finally(() => { if (installedPending === task) installedPending = null })
    installedPending = task
    return task
  }
  async function execute(operation: string, input: unknown, context: NativeBusinessContext): Promise<NativePluginResponse> {
    live(context)
    const args = parseInput(operation as NativePluginOperation, input)
    if (operation === 'snapshot') return summary()
    if (operation === 'catalog') {
      const a = args as NativePluginOperations['catalog']
      // `refresh:false` is a strict local-cache operation, including an empty cache.
      // PluginManager.getCatalog(false) may fetch on cache miss, so never use it here.
      if (a.refresh) await loadCatalog(true)
      else summary()
      live(context)
      if (!catalog) return summary()
      if (a.snapshotId !== null && a.snapshotId !== catalog.id) throw error('stale-snapshot')
      const query = a.query.toLocaleLowerCase()
      if (!query && a.filter === 'all') return page('catalog', catalog, catalog.items, a.offset, a.limit)
      const { selection } = catalog
      if (selection && selection.installed === installedState && selection.query === query && selection.filter === a.filter) {
        return page('catalog', catalog, selection.items, a.offset, a.limit)
      }
      const items = catalog.items.filter(item => {
        const badge = installedState.state === 'ready' && installed ? installedSources.has(item.source) : null
        return (!query || `${item.name} ${item.description} ${item.source}`.toLocaleLowerCase().includes(query))
          && (a.filter === 'all' || a.filter === 'installed' && badge === true || a.filter === 'not-installed' && badge === false
            || item.type.split(/[\s,]+/).includes(a.filter))
      })
      catalog.selection = { query, filter: a.filter, installed: installedState, items }
      return page('catalog', catalog, items, a.offset, a.limit)
    }
    if (operation === 'installed') {
      const a = args as NativePluginOperations['installed'] & { snapshotId?: string | null }
      // A null receipt explicitly rereads local configuration. Both forward and
      // backward pagination retain the exact successful collection identity.
      if (a.snapshotId == null && a.offset === 0) await loadInstalled()
      live(context)
      if (a.snapshotId != null && a.snapshotId !== installed?.id) throw error('stale-snapshot')
      return installedState.state === 'ready' && installed ? page('installed', installed, installed.items, a.offset, a.limit) : summary()
    }
    if (operation === 'prepare') {
      if (!summary().available.mutation) throw error('unavailable-or-busy')
      const a = args as NativePluginOperations['prepare']
      const source = normalizePackageSource(a.source)
      if (source !== a.source) throw error('invalid-source')
      // One explicit install/remove intent owns this actual manager call.
      const capturedScope = getScope()
      const guard = (): void => {
        live(context)
        if (getScope().id !== capturedScope.id) throw error('scope-changed')
        normalizePackageSource(source)
      }
      guard()
      const { action } = a
      const operationId = randomUUID()
      mutationOperationId = operationId
      operations.set(operationId, { kind: 'mutation', operationId, state: 'unknown', source, action, warning: 'plugins.pending' })
      let dispatched = false
      const task = (async (): Promise<NativePluginMutation> => {
        let result: NativePluginMutation
        try {
          await ports.manager[action](source, phase => { guard(); if (phase !== 'admit') dispatched = true })
          result = { kind: 'mutation', operationId, state: 'succeeded', source, action }
          // Preserve the mutation fact even when refresh notification or UI publication fails.
          try { await ports.resourcesChanged?.() } catch { result.warning = 'plugins.resources-refresh-failed' }
        } catch {
          // A returned failure closes this attempt. A still-running CLI keeps
          // the manager's original Promise pending and retains mutation above.
          result = { kind: 'mutation', operationId, state: 'failed', source, action,
            warning: 'plugins.mutation-failed' }
        }
        if (dispatched) {
          // Keep the last page on failure. Its badges become unknown until a
          // successful local read; no retry or mutation is triggered here.
          installedState = { state: 'unknown', id: installed?.id ?? null, total: installed?.items.length ?? 0 }
          if (catalog) { catalog.id = randomUUID(); catalogState.id = catalog.id }
          if (result.state === 'succeeded' && !retired) {
            try { await loadInstalled() } catch { result.warning = 'plugins.installed-failed' }
          }
        }
        operations.set(operationId, result)
        return result
      })().finally(() => { if (mutation === task) mutation = null })
      mutation = task
      const result = await task
      return { ...result }
    }
    if (operation === 'apply') throw error('invalid-ticket')
    if (operation === 'operation') {
      const result = operations.get((args as NativePluginOperations['operation']).operationId)
      if (!result) throw error('unknown-operation')
      return { ...result }
    }
    const a = args as NativePluginOperations['open']
    if (!ports.opener) throw error('unavailable')
    if (!catalog || a.snapshotId !== catalog.id) throw error('stale-snapshot')
    const item = catalog.items.find(v => v.source === a.source)
    const url = a.kind === 'package' ? item?.packageUrl : item?.npmUrl
    if (!url || !isOfficialPluginUrl(url, a.kind)) throw error('invalid-link')
    const snapshot = catalog
    const guard = () => {
      live(context)
      if (catalog !== snapshot) throw error('stale-snapshot')
    }
    try { await ports.opener(url, guard) } catch { throw error('open-failed') }
    return { kind: 'opened', source: a.source }
  }
  return {
    domain: 'plugins', operations: NATIVE_P5_PLUGIN_OPERATIONS,
    execute: (operation, args, context) => track(execute(operation, args, context).catch(failure => {
      const message = failure instanceof Error ? failure.message : ''
      throw /^plugins\.[a-z-]+$/.test(message) ? new Error(message) : error('unavailable')
    })),
    retire() { retired = true },
    async shutdown() { retired = true; await Promise.allSettled([...pending]) }
  }
}
