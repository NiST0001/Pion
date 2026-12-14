/** Exact SDK identities; display labels and API types are not model IDs. */
export interface SubagentModelSelection {
  provider: string
  id: string
}

export function validateSubagentModelSelection(value: unknown): SubagentModelSelection | null {
  if (value === null) return null
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('子代理模型格式无效')
  const input = value as Record<string, unknown>
  const valid = (text: unknown): text is string => typeof text === 'string' && text.length > 0
  if (!valid(input.provider) || !valid(input.id)) throw new Error('子代理模型 provider/id 无效')
  return { provider: input.provider, id: input.id }
}

/** Locked SDK ThinkingLevel values; individual model support is resolved by the SDK. */
export const SUBAGENT_THINKING_LEVELS = ['off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'] as const
export type SubagentThinkingLevel = typeof SUBAGENT_THINKING_LEVELS[number]

/** User-tunable limits/defaults, snapshotted once per batch. */
export interface SubagentSettings {
  maxParallel: number
  timeoutMinutes: number
  maxTurns: number
  maxResultChars: number
  /** Missing in legacy files; null inherits the main session model. */
  defaultModel?: SubagentModelSelection | null
  /** Missing in legacy files; null inherits the main session thinking level. */
  defaultThinkingLevel?: SubagentThinkingLevel | null
}

export const SUBAGENT_SETTING_KEYS = ['maxParallel', 'timeoutMinutes', 'maxTurns', 'maxResultChars'] as const
export function validSubagentSetting(key: typeof SUBAGENT_SETTING_KEYS[number], value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0
    && (key !== 'timeoutMinutes' || value * 60_000 <= 0x7fffffff)
}

export const DEFAULT_SUBAGENTS_ENABLED = false

export const DEFAULT_SUBAGENT_SETTINGS: Readonly<SubagentSettings> = Object.freeze({
  maxParallel: 3, timeoutMinutes: 10, maxTurns: 24, maxResultChars: 16000, defaultModel: null, defaultThinkingLevel: null
})

export function validateSubagentSettings(value: unknown): SubagentSettings {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('子代理设置格式无效')
  const input = value as Record<string, unknown>
  const result = { ...DEFAULT_SUBAGENT_SETTINGS }
  for (const key of SUBAGENT_SETTING_KEYS) {
    const number = input[key]
    if (!validSubagentSetting(key, number)) throw new Error(`子代理参数 ${key} 无效`)
    result[key] = number
  }
  result.defaultModel = input.defaultModel === undefined ? null : validateSubagentModelSelection(input.defaultModel)
  const thinking = input.defaultThinkingLevel
  if (thinking !== undefined && thinking !== null
    && (typeof thinking !== 'string' || !SUBAGENT_THINKING_LEVELS.includes(thinking as SubagentThinkingLevel))) {
    throw new Error('子代理思考等级无效')
  }
  result.defaultThinkingLevel = (thinking as SubagentThinkingLevel | null | undefined) ?? null
  return result
}
