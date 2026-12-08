import { SUBAGENT_LIMITS, SUBAGENT_THINKING_LEVELS, validateSubagentModelSelection, type SubagentSettings } from '../subagents'

export const NATIVE_P4_MODEL_OPERATIONS = ['snapshot', 'pageSnapshot', 'resolveCommand', 'setModel', 'setThinking', 'setProviderVisible', 'setSubagentDefaults', 'setSubagentSettings', 'login', 'logout', 'cancelAuth', 'authState', 'prepareAuth', 'replyAuth', 'openAuthUrl'] as const
export type NativeP4ModelsOperation = typeof NATIVE_P4_MODEL_OPERATIONS[number]
export interface NativeP4ModelIdentity { provider: string; id: string; transport: string }
export interface NativeP4ModelOption extends NativeP4ModelIdentity { name?: string; reasoning: boolean }
export interface NativeP4Provider { id: string; name: string; visible: boolean; configured: boolean | 'unknown' }
// Target stride. The host reduces it to fit the unchanged G1 metadata budget.
export const NATIVE_P4_MODELS_PAGE_SIZE = 32
export interface NativeCatalogModel extends NativeP4ModelOption {
  /** Session picker decoration only; catalogue membership stays complete. */
  visible?: boolean
  api: string
  contextWindow: number
  maxTokens: number
  cost: { input: number; output: number; cacheRead: number; cacheWrite: number }
}
export interface NativeModelCatalogMetadata {
  source: 'fixed-sdk-builtin-and-models-json'
  providers: { id: string; name: string; configured: 'unknown' }[]
  models: NativeCatalogModel[]
}
export interface NativeP4ModelsPagination {
  snapshotId: string
  provider: string | null
  providerOffset: number
  providerTotal: number
  modelOffset: number
  modelTotal: number
  catalogModelTotal: number
  runtimeModelTotal: number
  subagentModelTotal: number
  /** Accepted common stride (1–32), not the requested target. Advance each
   * unfinished array cursor by this value; the final array slice may be shorter. */
  pageSize: number
}
/** Public metadata only. No credentials, URLs, auth prompts, endpoints or raw SDK errors. */
export interface NativeP4ModelsSnapshot {
  availability: 'available' | 'unavailable'
  backendId: string | null
  catalogAvailability: 'available' | 'unavailable'
  catalog: NativeModelCatalogMetadata | null
  pagination: NativeP4ModelsPagination
  providersAvailability: 'available' | 'unavailable'
  subagentModelsAvailability: 'available' | 'unavailable'
  /** Full SDK-available runtime rows, including hidden ones. Only explicit
   * visible:true admits a row to the Composer card/search projection. */
  models: (NativeP4ModelOption & { visible?: boolean })[]
  providers: NativeP4Provider[]
  thinkingLevels: string[]
  selected: NativeP4ModelIdentity | null
  thinking: string | null
  subagents: SubagentSettings | null
  subagentModels: { provider: string; id: string }[]
  authentication: 'unsupported' | 'available'
}
export type NativeP4SubagentSettings = Pick<SubagentSettings, keyof typeof SUBAGENT_LIMITS>
export type NativeP4ModelArgs = Record<string, unknown>
function object(value: unknown): NativeP4ModelArgs {
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.getPrototypeOf(value) !== Object.prototype) throw new Error('Invalid models arguments')
  for (const descriptor of Object.values(Object.getOwnPropertyDescriptors(value))) if (!('value' in descriptor)) throw new Error('Invalid models property')
  return value as NativeP4ModelArgs
}
export function nativeModelText(value: unknown, max = 256): string {
  if (typeof value !== 'string' || !value.length || value.length > max || /[\s\u0000-\u001f\u007f]/u.test(value)) throw new Error('Invalid model identity')
  return value
}
/** Missing SDK metadata supplies no choices. Keep the order of valid levels;
 * absent entries never become slider positions or submitted values. */
export function nativeThinkingLevels(value: unknown): string[] {
  if (!Array.isArray(value)) return []
  if (value.length > 32) throw new Error('Invalid thinking levels metadata')
  const levels: string[] = []
  for (const entry of value) {
    try { levels.push(nativeModelText(entry, 64)) } catch { /* No choice for this entry. */ }
  }
  return levels
}
/** Optional SDK display metadata; spaces are valid and identity is separate. */
export function nativeModelDisplayName(value: unknown): string | undefined {
  if (typeof value === 'string' && value.length && value.length <= 256 && !/[\u0000-\u001f\u007f-\u009f]/u.test(value)) return value
}
function exact(args: NativeP4ModelArgs, keys: string[]): void {
  if (Reflect.ownKeys(args).length !== keys.length || keys.some(key => !Object.prototype.propertyIsEnumerable.call(args, key))) throw new Error('Invalid models fields')
}
function pageOffset(value: unknown): number {
  if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 0) throw new Error('Invalid models page offset')
  return value
}
export function parseNativeP4ModelsArgs(operation: string, value: unknown): NativeP4ModelArgs {
  const args = object(value)
  switch (operation) {
    case 'snapshot': case 'prepareAuth': exact(args, []); return {}
    case 'authState':
      if (Object.keys(args).length === 0) return {}
      exact(args, ['operationId', 'deviceCodeId'])
      for (const id of [args.operationId, args.deviceCodeId]) {
        if (typeof id !== 'string' || id.length !== 36 || !/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(id)) throw new Error('Invalid auth device receipt')
      }
      return { operationId: args.operationId, deviceCodeId: args.deviceCodeId }
    case 'pageSnapshot': {
      exact(args, ['snapshotId', 'provider', 'providerOffset', 'modelOffset', ...(Object.hasOwn(args, 'runtimeActual') ? ['runtimeActual'] : [])])
      if (Object.hasOwn(args, 'runtimeActual') && args.runtimeActual !== true) throw new Error('Invalid runtime snapshot intent')
      return { snapshotId: nativeModelText(args.snapshotId), provider: args.provider === null ? null : nativeModelText(args.provider, 128), providerOffset: pageOffset(args.providerOffset), modelOffset: pageOffset(args.modelOffset), ...(args.runtimeActual === true ? { runtimeActual: true } : {}) }
    }
    case 'resolveCommand': {
      exact(args, ['backendId', 'kind', 'arg', 'snapshotId', 'provider', 'providerOffset', 'modelOffset'])
      if (args.kind !== 'models' && args.kind !== 'thinking') throw new Error('Invalid models command')
      const cursor = parseNativeP4ModelsArgs('pageSnapshot', { snapshotId: args.snapshotId, provider: args.provider, providerOffset: args.providerOffset, modelOffset: args.modelOffset })
      return { ...cursor, backendId: nativeModelText(args.backendId), kind: args.kind, arg: nativeModelText(args.arg, 385) }
    }
    case 'cancelAuth':
      exact(args, ['operationId']); return { operationId: nativeModelText(args.operationId) }
    case 'replyAuth':
      exact(args, ['operationId', 'requestId', 'value'])
      if (typeof args.value !== 'string' || args.value.length > 16000) throw new Error('Invalid auth reply')
      return { operationId: nativeModelText(args.operationId), requestId: nativeModelText(args.requestId), value: args.value }
    case 'openAuthUrl':
      exact(args, ['operationId', 'linkId'])
      return { operationId: nativeModelText(args.operationId), linkId: nativeModelText(args.linkId) }
    case 'setModel':
      exact(args, ['backendId', 'provider', 'id', 'transport'])
      return { backendId: nativeModelText(args.backendId), provider: nativeModelText(args.provider, 128), id: nativeModelText(args.id), transport: nativeModelText(args.transport, 64) }
    case 'setThinking':
      exact(args, ['backendId', 'level'])
      return { backendId: nativeModelText(args.backendId), level: nativeModelText(args.level, 64) }
    case 'setProviderVisible': {
      const paged = Object.hasOwn(args, 'snapshotId') || Object.hasOwn(args, 'providerOffset')
      exact(args, paged ? ['provider', 'visible', 'snapshotId', 'providerOffset'] : ['provider', 'visible'])
      if (typeof args.visible !== 'boolean') throw new Error('Invalid provider visibility')
      return { provider: nativeModelText(args.provider, 128), visible: args.visible,
        ...(paged ? { snapshotId: nativeModelText(args.snapshotId), providerOffset: pageOffset(args.providerOffset) } : {}) }
    }
    case 'setSubagentSettings': {
      const keys = Object.keys(SUBAGENT_LIMITS) as (keyof NativeP4SubagentSettings)[]
      exact(args, keys)
      const result = {} as NativeP4SubagentSettings
      for (const key of keys) {
        const number = args[key]
        const { min, max } = SUBAGENT_LIMITS[key]
        if (typeof number !== 'number' || !Number.isInteger(number) || number < min || number > max) throw new Error(`Invalid subagent limit: ${key}`)
        result[key] = number
      }
      return result
    }
    case 'setSubagentDefaults': {
      // Both fields are explicit: omitted values never turn into inherit/null.
      exact(args, ['model', 'thinking'])
      const model = validateSubagentModelSelection(args.model)
      if (args.thinking !== null && !SUBAGENT_THINKING_LEVELS.includes(args.thinking as never)) throw new Error('Invalid subagent thinking')
      return { model, thinking: args.thinking }
    }
    case 'login':
      exact(args, ['provider', 'authType'])
      if (args.authType !== 'oauth' && args.authType !== 'api_key') throw new Error('Invalid provider auth type')
      return { provider: nativeModelText(args.provider, 128), authType: args.authType }
    case 'logout':
      exact(args, ['provider']); return { provider: nativeModelText(args.provider, 128) }
    default: throw new Error('Unsupported models operation')
  }
}
