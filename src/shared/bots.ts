import type { SubagentThinkingLevel as ThinkingLevel } from './subagents'

export interface BotModel { provider: string; id: string }
export type Stage = 'understanding' | 'decision' | 'action'
export interface RoleProfile { model: BotModel | null; thinkingLevel: ThinkingLevel | null }
export const defaultBotWindow = { contextTurns: 32, contextTokens: 128_000 }
export interface BotSettings {
  contextTurns: number
  contextTokens: number
  mode: 'direct' | 'cognition'
  mainThinkingLevel: ThinkingLevel | null
  models: Record<Stage, BotModel | null>
  reflection?: 'quiet' | 'proactive'
  autoMemory?: boolean
  thinkingLevels: Record<Stage, ThinkingLevel | null>
  customStages: { enabled: boolean; stages: Record<Stage, { prompt: string; outputSchema: string }> }
  workerProfile: RoleProfile & { mode: 'fixed' | 'auto' }
  memoryProfile: RoleProfile
}
export function botThinkingLevel(settings: BotSettings, role: Stage | 'memory' | 'worker') {
  const { model, thinkingLevel } = role === 'memory' ? settings.memoryProfile : role === 'worker' ? settings.workerProfile
    : { model: settings.models[role], thinkingLevel: settings.thinkingLevels[role] }
  return thinkingLevel ?? (model ? null : settings.mainThinkingLevel)
}
export function botSettings(mode: BotSettings['mode']): BotSettings {
  const stage = () => ({ prompt: '', outputSchema: '' })
  return { mode, ...defaultBotWindow, ...(mode === 'cognition' && { autoMemory: true }), mainThinkingLevel: null, models: { understanding: null, decision: null, action: null },
    thinkingLevels: { understanding: null, decision: null, action: null },
    customStages: { enabled: false, stages: { understanding: stage(), decision: stage(), action: stage() } },
    workerProfile: { mode: 'fixed', model: null, thinkingLevel: null }, memoryProfile: { model: null, thinkingLevel: null } }
}
export type Embedding = {
  identifier: string; modelRevision: string; dimensions?: number
  profile?: string // Older memory-models.json files stored the preset instead of the width.
} & ({ port: number; provider?: never } | { provider: string; port?: never })
export interface DailyCollection { enabled: boolean; localTime: string }
export const dailyDefault: DailyCollection = { enabled: false, localTime: '03:00' }
export interface BotDraft {
  maintenance?: DailyCollection
  autoSoul?: boolean
  projects?: string[]
  name: string; description: string; instructions: string; tools: string[]; model: BotModel
  settings: BotSettings; rule: string; soul?: string; embedding: Embedding | null; pluginIds?: string[]
}
export interface Bot extends BotDraft {
  soul: string; botId: string; organizationId: string; workspaceBindingId: string; status: 'active' | 'archived'
  lastCollectionDay?: number | null
  cwd: string; sessionId: string | null; sessionPath: string | null
}
export interface Fact {
  id: string; content: string; weight: number; confidence: number; revision: number
}
export type MemoryChange = { operation: 'remember' | 'update' | 'forget'; id?: string; content: string; weight: number; confidence: number }
export interface BotTurnEntry { id: string; parentId: string | null; role: 'user' | 'assistant'; text: string; error?: 'assistant-error' }
export interface BotRun {
  role: Stage | 'memory' | 'worker' | 'daily' | 'retain'
  model: BotModel | null
  thinkingLevel?: string | null
  session?: string
  runId?: string
  reflection?: boolean
  started: number
  ended?: number
  status: 'running' | 'completed' | 'failed' | 'aborted' | 'disconnected'
  tokens?: number
  usage?: { input: number; output: number; cacheRead: number; cacheWrite: number }
  tools?: { at: number; label: string }[]
  task?: string
  output?: string
  error?: string
}
export type BotOperation =
  | { action: 'activity'; run: BotRun }
  | { action: 'profile' }
  | { action: 'reflect' }
  | { action: 'note'; summary: string; sources: Pick<Fact, 'id' | 'revision'>[] }
  | { action: 'recall'; query: string }
  | { action: 'retain'; entries: BotTurnEntry[] }
  | { action: 'daily' }
  | { action: 'pauseDaily' }
  | { action: 'commit'; changes: MemoryChange[]; sources?: Pick<Fact, 'id' | 'revision'>[] }
export type BotChannel = (operation: BotOperation) => Promise<unknown>
