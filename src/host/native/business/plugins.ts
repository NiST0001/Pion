import { randomUUID } from 'node:crypto'
import { isClosedPluginCliFailure, isOfficialPluginUrl, normalizePackageSource, type PluginManager } from '../../../main/plugin-manager'
import type { PluginCatalogItem } from '../../../shared/types'
import { NATIVE_P5_PLUGIN_OPERATIONS, NATIVE_PLUGIN_PAGE_BYTES, parseNativePluginInput,
  type NativePluginOperation, type NativePluginOperations, type NativePluginResponse,
  type NativePluginScope, type NativePluginItem, type NativePluginPage,
  type NativePluginMutation, type NativePluginSnapshot, type NativePluginCollectionState,
  type NativePluginConfirmation } from '../../../shared/desktop-protocol/native-p5-plugins'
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
interface Ticket { value: NativePluginConfirmation; ownerId: number; issuedIntent: number }
function bounded(value: string, bytes: number): string {
  let out = ''
  for (const char of value.replace(/[\u0000-\u001f\u007f]/g, ' ')) {
    if (Buffer.byteLength(out + char, 'utf8') > bytes) break
    out += char
  }
  return out
}
function error(code: string): Error { return new Error(`plugins.${code}`) }

/** Global domain, single composition manager. No constructor I/O and no automatic fetching/retry. */
export function createNativeP5PluginsDomain(ports: NativeP5PluginsPorts): NativeBusinessDomain {
  let retired = false
  let scope: NativePluginScope | null = ports.scope
    ? { kind: 'agent-user', id: ports.scope.id, label: bounded(ports.scope.label, 128) } : null
  let catalog: Collection | null = null
  let installed: Collection | null = null
  let catalogState: NativePluginCollectionState = { state: 'unloaded', id: null, total: 0, stale: false }
  let installedState: NativePluginCollectionState = { state: 'unknown', id: null, total: 0 }
  let mutation: Promise<NativePluginMutation> | null = null
  let mutationOperationId: string | null = null
  let catalogPending: Promise<void> | null = null
  let installedPending: Promise<void> | null = null
  const tickets = new Map<string, Ticket>()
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
    if (!next || next.kind !== 'agent-user' || !/^[a-zA-Z0-9._:-]{1,128}$/.test(next.id) || !next.label) throw error('unavailable')
    if (scope && scope.id !== next.id) throw error('scope-changed')
    scope ??= { kind: 'agent-user', id: next.id, label: bounded(next.label, 128) }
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
    const lastMutation = mutationOperationId ? operations.get(mutationOperationId) : undefined
    const mutationState = mutation ? 'pending' : lastMutation?.state === 'unknown' ? 'unknown' : 'idle'
    return { kind: 'snapshot', scope: scope ? { ...scope } : null,
      catalogState: { ...catalogState, stale: catalogState.stale || cached?.stale || false },
      installedState: { ...installedState }, mutationState, mutationOperationId,
      available: { catalog: !retired, installed: !retired && !!(ports.scope || ports.getScope),
        mutation: !retired && ports.mutationAvailable && !!(ports.scope || ports.getScope) && mutationState === 'idle',
        open: !retired && !!ports.opener } }
  }
  function project(item: PluginCatalogItem): NativePluginItem {
    // Exact source/link identity is retained; oversized identity is rejected, never truncated.
    if (normalizePackageSource(item.source) !== item.source || Buffer.byteLength(item.source) > 2048
      || item.packageUrl && !isOfficialPluginUrl(item.packageUrl, 'package')
      || item.npmUrl && !isOfficialPluginUrl(item.npmUrl, 'npm')) throw error('invalid-data')
    return { name: bounded(item.name, 256), description: bounded(item.description, 512), type: bounded(item.type, 64),
      source: item.source, packageUrl: item.packageUrl,
      ...(item.npmUrl ? { npmUrl: item.npmUrl } : {}),
      ...(Number.isSafeInteger(item.downloads) && Number(item.downloads) >= 0 ? { downloads: item.downloads } : {}),
      installed: installedState.state === 'ready' && installed ? installed.items.some(v => v.source === item.source) : null }
  }
  function page(collection: 'catalog' | 'installed', data: Collection, items: PluginCatalogItem[], offset: number, limit: number): NativePluginPage {
    const result: NativePluginPage = { kind: 'page', collection, snapshotId: data.id, total: items.length, offset, items: [] }
    for (const item of items.slice(offset, offset + limit)) {
      result.items.push(project(item))
      if (Buffer.byteLength(JSON.stringify(result)) > NATIVE_PLUGIN_PAGE_BYTES) {
        result.items.pop()
        if (!result.items.length) throw error('page-budget')
        break
      }
    }
    return result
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
    const args = parseNativePluginInput(operation as NativePluginOperation, input)
    if (operation === 'snapshot') return summary()
    if (operation === 'catalog') {
      const a = args as NativePluginOperations['catalog']
      if (a.refresh || !catalog && a.snapshotId === null) await loadCatalog(a.refresh)
      live(context)
      if (!catalog) return summary()
      if (a.snapshotId !== null && a.snapshotId !== catalog.id) throw error('stale-snapshot')
      const query = a.query.toLocaleLowerCase()
      const items = catalog.items.filter(item => {
        const badge = installedState.state === 'ready' && installed ? installed.items.some(v => v.source === item.source) : null
        return (!query || `${item.name} ${item.description} ${item.source}`.toLocaleLowerCase().includes(query))
          && (a.filter === 'all' || a.filter === 'installed' && badge === true || a.filter === 'not-installed' && badge === false
            || item.type.split(/[\s,]+/).includes(a.filter))
      })
      return page('catalog', catalog, items, a.offset, a.limit)
    }
    if (operation === 'installed') {
      await loadInstalled(); live(context)
      const a = args as NativePluginOperations['installed']
      return installedState.state === 'ready' && installed ? page('installed', installed, installed.items, a.offset, a.limit) : summary()
    }
    if (operation === 'prepare') {
      if (!summary().available.mutation) throw error('unavailable-or-busy')
      const a = args as NativePluginOperations['prepare']
      const source = normalizePackageSource(a.source)
      if (source !== a.source) throw error('invalid-source')
      const value: NativePluginConfirmation = { kind: 'confirmation', ticket: randomUUID(), action: a.action, source,
        scope: getScope(), risk: '可能执行第三方代码并修改当前 Agent 用户级包配置。请核对来源后确认。' }
      // Only latest prepared intent is usable; no timer-based ticket expiry.
      tickets.clear()
      tickets.set(value.ticket, { value: Object.freeze({ ...value, scope: Object.freeze({ ...value.scope }) }),
        ownerId: context.ownerId, issuedIntent: context.intentRevision })
      return { ...value, scope: { ...value.scope } }
    }
    if (operation === 'apply') {
      const a = args as NativePluginOperations['apply']
      const ticket = tickets.get(a.ticket)
      tickets.delete(a.ticket)
      if (!ticket || ticket.ownerId !== context.ownerId || context.intentRevision <= ticket.issuedIntent) throw error('invalid-ticket')
      if (!summary().available.mutation) throw error('unavailable-or-busy')
      const guard = (): void => {
        live(context)
        if (getScope().id !== ticket.value.scope.id) throw error('scope-changed')
        normalizePackageSource(ticket.value.source)
      }
      guard()
      const { source, action } = ticket.value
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
        } catch (failure) {
          const closeUnknown = dispatched && !isClosedPluginCliFailure(failure)
          result = { kind: 'mutation', operationId, state: closeUnknown ? 'unknown' : 'failed', source, action,
            warning: closeUnknown ? 'plugins.mutation-unknown' : 'plugins.mutation-failed' }
        }
        if (dispatched) {
          installed = null
          installedState = { state: 'unknown', id: null, total: 0 }
          if (catalog) { catalog.id = randomUUID(); catalogState.id = catalog.id }
        }
        operations.set(operationId, result)
        return result
      })().finally(() => { if (mutation === task) mutation = null })
      mutation = task
      const result = await task
      live(context)
      return { ...result }
    }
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
    try { await ports.opener(url, guard); guard() } catch { throw error('open-failed') }
    return { kind: 'opened', source: a.source }
  }
  return {
    domain: 'plugins', operations: NATIVE_P5_PLUGIN_OPERATIONS,
    parse: (operation, args) => parseNativePluginInput(operation as NativePluginOperation, args),
    execute: (operation, args, context) => track(execute(operation, args, context).catch(failure => {
      const message = failure instanceof Error ? failure.message : ''
      throw /^plugins\.[a-z-]+$/.test(message) ? new Error(message) : error('unavailable')
    })),
    retire() { retired = true; tickets.clear() },
    async shutdown() { retired = true; tickets.clear(); await Promise.allSettled([...pending]) }
  }
}
