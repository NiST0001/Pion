import { SUBAGENT_THINKING_LEVELS, validateSubagentModelSelection, type SubagentSettings } from '../subagents'

export const NATIVE_P4_MODEL_OPERATIONS = ['snapshot', 'pageSnapshot', 'resolveCommand', 'setModel', 'setThinking', 'setProviderVisible', 'setSubagentDefaults', 'login', 'logout', 'cancelAuth', 'authState', 'prepareAuth', 'replyAuth', 'openAuthUrl'] as const
export type NativeP4ModelsOperation = typeof NATIVE_P4_MODEL_OPERATIONS[number]
export interface NativeP4ModelIdentity { provider: string; id: string; transport: string }
export interface NativeP4ModelOption extends NativeP4ModelIdentity { name?: string; reasoning: boolean }
export interface NativeP4Provider { id: string; name: string; visible: boolean; configured: boolean | 'unknown' }
// Two maximally sized UTF-8 metadata rows per array fit the unchanged conservative
// 192 KiB G1 metadata projection, including duplicated catalog provider metadata.
export const NATIVE_P4_MODELS_PAGE_SIZE = 2
export interface NativeCatalogModel extends NativeP4ModelOption {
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
  pageSize: typeof NATIVE_P4_MODELS_PAGE_SIZE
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
  models: NativeP4ModelOption[]
  providers: NativeP4Provider[]
  thinkingLevels: string[]
  selected: NativeP4ModelIdentity | null
  thinking: string | null
  subagents: SubagentSettings
  subagentModels: { provider: string; id: string }[]
  authentication: 'unsupported' | 'available'
}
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
function exact(args: NativeP4ModelArgs, keys: string[]): void {
  if (Object.keys(args).length !== keys.length || keys.some(key => !Object.hasOwn(args, key))) throw new Error('Invalid models fields')
}
export function parseNativeP4ModelsArgs(operation: string, value: unknown): NativeP4ModelArgs {
  const args = object(value)
  switch (operation) {
    case 'snapshot': case 'authState': case 'prepareAuth': exact(args, []); return {}
    case 'pageSnapshot': {
      exact(args, ['snapshotId', 'provider', 'providerOffset', 'modelOffset', ...(Object.hasOwn(args, 'runtimeActual') ? ['runtimeActual'] : [])])
      if (Object.hasOwn(args, 'runtimeActual') && args.runtimeActual !== true) throw new Error('Invalid runtime snapshot intent')
      for (const key of ['providerOffset', 'modelOffset']) {
        if (!Number.isSafeInteger(args[key]) || (args[key] as number) < 0 || (args[key] as number) % NATIVE_P4_MODELS_PAGE_SIZE !== 0) throw new Error('Invalid models page offset')
      }
      return { snapshotId: nativeModelText(args.snapshotId), provider: args.provider === null ? null : nativeModelText(args.provider, 128), providerOffset: args.providerOffset, modelOffset: args.modelOffset, ...(args.runtimeActual === true ? { runtimeActual: true } : {}) }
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
    case 'setProviderVisible':
      exact(args, ['provider', 'visible'])
      if (typeof args.visible !== 'boolean') throw new Error('Invalid provider visibility')
      return { provider: nativeModelText(args.provider, 128), visible: args.visible }
    case 'setSubagentDefaults': {
      // Both fields are explicit: omitted values never turn into inherit/null.
      exact(args, ['model', 'thinking'])
      const model = validateSubagentModelSelection(args.model)
      if (args.thinking !== null && !SUBAGENT_THINKING_LEVELS.includes(args.thinking as never)) throw new Error('Invalid subagent thinking')
      return { model, thinking: args.thinking }
    }
    case 'login':
      exact(args, ['provider', 'authType'])
      if (args.authType !== 'oauth') throw new Error('Native auth supports explicit OAuth only')
      return { provider: nativeModelText(args.provider, 128), authType: 'oauth' }
    case 'logout':
      exact(args, ['provider']); return { provider: nativeModelText(args.provider, 128) }
    default: throw new Error('Unsupported models operation')
  }
}
