/** P5 plugins is global: the enclosing business request must carry target:null.
 * IDs are connection-owned opaque receipts. Full catalogs and raw installer output stay in host.
 */
export const NATIVE_PLUGIN_PAGE_BYTES = 1024 * 1024
export type NativePluginFilter = 'all' | 'extension' | 'skill' | 'theme' | 'prompt' | 'package' | 'installed' | 'not-installed'
export type NativePluginAction = 'install' | 'uninstall'
export interface NativePluginScope { kind: 'agent-user'; id: string; label: string }
export interface NativePluginItem {
  name: string; description: string; type: string; source: string; packageUrl: string
  npmUrl?: string; downloads?: number; installed: boolean | null
}
export interface NativePluginCollectionState {
  state: 'unloaded' | 'unknown' | 'ready' | 'error'; id: string | null; total: number
  stale?: boolean; errorCode?: string
}
export interface NativePluginSnapshot {
  kind: 'snapshot'; scope: NativePluginScope | null
  catalogState: NativePluginCollectionState; installedState: NativePluginCollectionState
  mutationState: 'idle' | 'pending' | 'unknown'
  mutationOperationId: string | null
  available: { catalog: boolean; installed: boolean; mutation: boolean; open: boolean }
}
export interface NativePluginPage {
  kind: 'page'; collection: 'catalog' | 'installed'; snapshotId: string; total: number; offset: number; items: NativePluginItem[]
}
export interface NativePluginConfirmation {
  kind: 'confirmation'; ticket: string; action: NativePluginAction; source: string; scope: NativePluginScope; risk: string
}
export interface NativePluginMutation {
  kind: 'mutation'; operationId: string; state: 'succeeded' | 'failed' | 'unknown'
  source: string; action: NativePluginAction; warning?: string
}
export interface NativePluginOpened { kind: 'opened'; source: string }
export type NativePluginResponse = NativePluginSnapshot | NativePluginPage | NativePluginConfirmation | NativePluginMutation | NativePluginOpened
export interface NativePluginOperations {
  snapshot: Record<string, never>
  catalog: { refresh: boolean; offset: number; limit: number; query: string; filter: NativePluginFilter; snapshotId: string | null }
  installed: { offset: number; limit: number; snapshotId?: string | null }
  prepare: { action: NativePluginAction; source: string }
  apply: { ticket: string; confirmed: true }
  operation: { operationId: string }
  open: { snapshotId: string; source: string; kind: 'package' | 'npm' }
}
export const NATIVE_P5_PLUGIN_OPERATIONS = ['snapshot', 'catalog', 'installed', 'prepare', 'apply', 'operation', 'open'] as const
export type NativePluginOperation = keyof NativePluginOperations
const filters: NativePluginFilter[] = ['all', 'extension', 'skill', 'theme', 'prompt', 'package', 'installed', 'not-installed']
function text(value: unknown, _max: number): value is string {
  return typeof value === 'string'
}
/** Strict keys; source identity is validated again at the manager dispatch boundary. */
export function parseNativePluginInput<K extends NativePluginOperation>(operation: K, input: unknown): NativePluginOperations[K] {
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw new Error('plugins.invalid-input')
  const v = input as Record<string, unknown>
  const keys: Record<NativePluginOperation, string[]> = {
    snapshot: [], catalog: ['refresh', 'offset', 'limit', 'query', 'filter', 'snapshotId'],
    installed: ['offset', 'limit', ...(Object.hasOwn(v, 'snapshotId') ? ['snapshotId'] : [])], prepare: ['action', 'source'], apply: ['ticket', 'confirmed'],
    operation: ['operationId'], open: ['snapshotId', 'source', 'kind']
  }
  const allowed = keys[operation]
  if (!allowed || allowed.some(k => !Object.hasOwn(v, k))) throw new Error('plugins.invalid-input')
  const page = () => Number.isSafeInteger(v.offset) && Number(v.offset) >= 0 && Number.isSafeInteger(v.limit) && Number(v.limit) >= 1
  const valid = operation === 'snapshot'
    || operation === 'catalog' && page() && typeof v.refresh === 'boolean' && text(v.query, 256) && filters.includes(v.filter as NativePluginFilter) && (v.snapshotId === null || text(v.snapshotId, 128))
    || operation === 'installed' && page() && (!Object.hasOwn(v, 'snapshotId') || v.snapshotId === null
      || typeof v.snapshotId === 'string' && /^[a-zA-Z0-9._:-]+$/.test(v.snapshotId))
    || operation === 'prepare' && ['install', 'uninstall'].includes(String(v.action)) && text(v.source, 2048) && v.source.length > 0
    || operation === 'apply' && text(v.ticket, 128) && v.confirmed === true
    || operation === 'operation' && text(v.operationId, 128)
    || operation === 'open' && text(v.snapshotId, 128) && text(v.source, 2048) && ['package', 'npm'].includes(String(v.kind))
  if (!valid) throw new Error('plugins.invalid-input')
  return v as unknown as NativePluginOperations[K]
}
