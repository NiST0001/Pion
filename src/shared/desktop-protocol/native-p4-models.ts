import type { AddModelProviderInput } from '../types'
import { SUBAGENT_SETTING_KEYS, SUBAGENT_THINKING_LEVELS, validSubagentSetting, validateSubagentModelSelection, type SubagentSettings } from '../subagents'

export const NATIVE_P4_MODEL_OPERATIONS = ['snapshot', 'pageSnapshot', 'resolveCommand', 'setModel', 'setThinking', 'setProviderVisible', 'addProvider', 'setSubagentDefaults', 'setSubagentSettings', 'login', 'logout', 'cancelAuth', 'authState', 'prepareAuth', 'replyAuth', 'openAuthUrl'] as const
export type NativeP4ModelsOperation = typeof NATIVE_P4_MODEL_OPERATIONS[number]
export interface NativeP4ModelIdentity { provider: string; id: string; transport: string }
export interface NativeP4ModelOption extends NativeP4ModelIdentity { name?: string; reasoning: boolean }
export interface NativeP4Provider { id: string; name: string; visible: boolean; configured: boolean | 'unknown' }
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
  /** Accepted common stride, not the requested target. Advance each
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
/** Public configuration only; API keys use the existing replyAuth secret channel. */
export type NativeP4AddProvider = Omit<AddModelProviderInput, 'apiKey'>
export type NativeP4SubagentSettings = Pick<SubagentSettings, typeof SUBAGENT_SETTING_KEYS[number]>
export type NativeP4ModelArgs = Record<string, unknown>
function object(value: unknown): NativeP4ModelArgs {
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.getPrototypeOf(value) !== Object.prototype) throw new Error('Invalid models arguments')
  for (const descriptor of Object.values(Object.getOwnPropertyDescriptors(value))) if (!('value' in descriptor)) throw new Error('Invalid models property')
  return value as NativeP4ModelArgs
}
export function nativeModelText(value: unknown): string {
  if (typeof value !== 'string' || !value.length) throw new Error('Invalid model identity')
  return value
}
/** Missing SDK metadata supplies no choices. Keep the order of valid levels;
 * absent entries never become slider positions or submitted values. */
export function nativeThinkingLevels(value: unknown): string[] {
  if (!Array.isArray(value)) return []
  const levels: string[] = []
  for (const entry of value) {
    try { levels.push(nativeModelText(entry)) } catch { /* No choice for this entry. */ }
  }
  return levels
}
/** Optional SDK display metadata; spaces are valid and identity is separate. */
export function nativeModelDisplayName(value: unknown): string | undefined {
  if (typeof value === 'string' && value.length) return value
}
function exact(args: NativeP4ModelArgs, keys: string[]): void {
  if (keys.some(key => !Object.hasOwn(args, key))) throw new Error('Invalid models fields')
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
      return { snapshotId: nativeModelText(args.snapshotId), provider: args.provider === null ? null : nativeModelText(args.provider), providerOffset: pageOffset(args.providerOffset), modelOffset: pageOffset(args.modelOffset), ...(args.runtimeActual === true ? { runtimeActual: true } : {}) }
    }
    case 'resolveCommand': {
      exact(args, ['backendId', 'kind', 'arg', 'snapshotId', 'provider', 'providerOffset', 'modelOffset'])
      if (args.kind !== 'models' && args.kind !== 'thinking') throw new Error('Invalid models command')
      const cursor = parseNativeP4ModelsArgs('pageSnapshot', { snapshotId: args.snapshotId, provider: args.provider, providerOffset: args.providerOffset, modelOffset: args.modelOffset })
      return { ...cursor, backendId: nativeModelText(args.backendId), kind: args.kind, arg: nativeModelText(args.arg) }
    }
    case 'cancelAuth':
      exact(args, ['operationId']); return { operationId: nativeModelText(args.operationId) }
    case 'replyAuth':
      exact(args, ['operationId', 'requestId', 'value'])
      if (typeof args.value !== 'string') throw new Error('Invalid auth reply')
      return { operationId: nativeModelText(args.operationId), requestId: nativeModelText(args.requestId), value: args.value }
    case 'openAuthUrl':
      exact(args, ['operationId', 'linkId'])
      return { operationId: nativeModelText(args.operationId), linkId: nativeModelText(args.linkId) }
    case 'setModel':
      exact(args, ['backendId', 'provider', 'id', 'transport'])
      return { backendId: nativeModelText(args.backendId), provider: nativeModelText(args.provider), id: nativeModelText(args.id), transport: nativeModelText(args.transport) }
    case 'setThinking':
      exact(args, ['backendId', 'level'])
      return { backendId: nativeModelText(args.backendId), level: nativeModelText(args.level) }
    case 'setProviderVisible': {
      if (Object.hasOwn(args, 'preset')) {
        exact(args, ['snapshotId', 'preset'])
        if (args.preset !== 'all' && args.preset !== 'none' && args.preset !== 'configured') throw new Error('Invalid visibility preset')
        return { snapshotId: nativeModelText(args.snapshotId), preset: args.preset }
      }
      const paged = Object.hasOwn(args, 'snapshotId') || Object.hasOwn(args, 'providerOffset')
      exact(args, paged ? ['provider', 'visible', 'snapshotId', 'providerOffset'] : ['provider', 'visible'])
      if (typeof args.visible !== 'boolean') throw new Error('Invalid provider visibility')
      return { provider: nativeModelText(args.provider), visible: args.visible,
        ...(paged ? { snapshotId: nativeModelText(args.snapshotId), providerOffset: pageOffset(args.providerOffset) } : {}) }
    }
    case 'addProvider': {
      exact(args, ['providerId', 'baseUrl', 'api', 'modelIds', 'contextWindow', 'maxTokens', 'reasoning', 'imageInput', 'authHeader'])
      if (typeof args.providerId !== 'string' || !args.providerId.length) throw new Error('Invalid provider ID')
      if (!['openai-completions', 'openai-responses', 'anthropic-messages', 'google-generative-ai'].includes(args.api as string)) throw new Error('Invalid provider API')
      if (typeof args.baseUrl !== 'string') throw new Error('Invalid provider URL')
      let url: URL
      try { url = new URL(args.baseUrl) } catch { throw new Error('Invalid provider URL') }
      if (!['http:', 'https:'].includes(url.protocol)) throw new Error('Invalid provider URL')
      if (!Array.isArray(args.modelIds) || !args.modelIds.length) throw new Error('Invalid provider models')
      const modelIds = [...new Set(args.modelIds.map(id => nativeModelText(id)))]
      if (typeof args.contextWindow !== 'number' || !Number.isSafeInteger(args.contextWindow) || args.contextWindow < 1) throw new Error('Invalid context window')
      if (typeof args.maxTokens !== 'number' || !Number.isSafeInteger(args.maxTokens) || args.maxTokens < 1 || args.maxTokens > args.contextWindow) throw new Error('Invalid max tokens')
      for (const key of ['reasoning', 'imageInput', 'authHeader']) if (typeof args[key] !== 'boolean') throw new Error('Invalid provider capability')
      const { providerId, baseUrl, api, contextWindow, maxTokens, reasoning, imageInput, authHeader } = args
      return { providerId, baseUrl, api, modelIds, contextWindow, maxTokens, reasoning, imageInput, authHeader }
    }
    case 'setSubagentSettings': {
      const keys = [...SUBAGENT_SETTING_KEYS]
      exact(args, keys)
      const result = {} as NativeP4SubagentSettings
      for (const key of keys) {
        const number = args[key]
        if (!validSubagentSetting(key, number)) throw new Error(`Invalid subagent limit: ${key}`)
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
      return { provider: nativeModelText(args.provider), authType: args.authType }
    case 'logout':
      exact(args, ['provider']); return { provider: nativeModelText(args.provider) }
    default: throw new Error('Unsupported models operation')
  }
}
