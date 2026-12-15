import type { SessionTask } from '../types'
import { validateNativeHistoryParams, type NativeHistoryTarget } from './native-history'

/** Display-only full branch projection; never a live task-state receipt. */
export interface NativeP4PersistedTaskDisplay {
  status: 'persisted-display'
  target: NativeHistoryTarget
  sourceRevision: string
  leafId: string | null
  tasks: SessionTask[]
}
export interface NativeP4PersistedTasksSnapshot {
  status: 'persisted-display'
  persistedDisplay: NativeP4PersistedTaskDisplay
  taskState: 'unavailable'
  runsState: 'unavailable'
  childrenState: 'unavailable'
}
import type { RunOperationState, RunToolTiming, TokenUsage } from '../operations'
import type { SubagentSessionRow, SubagentSessionSummary } from '../subagent-sessions'

export const NATIVE_P4_TASK_OPERATIONS = ['snapshot', 'edit', 'history.read', 'run.detail', 'subagent.list', 'subagent.detail', 'subagent.sidebar'] as const
export type NativeP4TaskOperation = typeof NATIVE_P4_TASK_OPERATIONS[number]
/** Captured from an existing backend; this DTO never creates a runtime. */
export interface NativeP4TaskScope {
  cwd: string
  sessionPath: string
  sessionId: string
  backendId: string
  /** RunStore incarnation differs from the display backend ID. */
  usageBackendId?: string
  revision: number
}
export type TaskEdit =
  | { action: 'create'; subject: string; description: string }
  | { action: 'update'; id: number; subject: string; description: string }
  | { action: 'start' | 'delete' | 'complete' | 'reopen'; id: number }
  | { action: 'clearCompleted' }
export interface NativeP4TaskArgs { runtimeId?: string; parentToolCallId?: string; change?: TaskEdit; id?: string; backendId?: string; revision?: number; historyTarget?: NativeHistoryTarget }
export interface NativeP4Run {
  id: string
  revision: number
  state: RunOperationState
  kind: string
  provider?: string
  modelId?: string
  dispatchedAt?: number
  agentStartedAt?: number
  settledAt?: number
  usage: TokenUsage
  tools: RunToolTiming[]
  toolsTruncated: boolean
}
export interface NativeP4TasksSnapshot {
  scope: NativeP4TaskScope
  /** Unknown is distinct from a positively observed empty snapshot. */
  taskState: 'available' | 'unavailable'
  tasks?: SessionTask[]
  runs: NativeP4Run[]
  runsState: 'available' | 'unavailable'
  metricsWindow: 'existing-backend-only'
  persistedDisplay?: NativeP4PersistedTaskDisplay
}
export interface NativeP4SubagentList { scope: NativeP4TaskScope; revision: number; sessions: SubagentSessionSummary[]; readOnly: true }
export interface NativeP4SubagentDetail { scope: NativeP4TaskScope; session: SubagentSessionSummary & { rows: SubagentSessionRow[] }; readOnly: true }
export type NativeP4TaskResult = { revision: number; sessions: SubagentSessionSummary[]; readOnly: true; session?: NativeP4SubagentDetail['session'] }
  | { status: 'applied' } | NativeP4TasksSnapshot | NativeP4PersistedTasksSnapshot | NativeP4SubagentList | NativeP4SubagentDetail
  | { scope: NativeP4TaskScope; run: NativeP4Run }
  | { status: 'unavailable'; reason: 'scope-unverified' | 'not-retained' | 'source-unavailable' }

export function parseNativeP4TaskArgs(operation: string, value: unknown): NativeP4TaskArgs {
  if (!NATIVE_P4_TASK_OPERATIONS.includes(operation as NativeP4TaskOperation)
    || !value || typeof value !== 'object' || Array.isArray(value)) throw new Error('Invalid tasks request')
  const args = value as Record<string, unknown>
  if (operation === 'edit') {
    const c = args.change as Record<string, unknown>
    if (!validId(args.backendId) || !c || typeof c !== 'object') throw new Error('Missing task edit')
    const { action, subject, description, id } = c
    if (action === 'clearCompleted') return { backendId: args.backendId, change: { action } }
    if (action === 'create' || action === 'update') {
      if (typeof subject !== 'string' || !subject.trim() || typeof description !== 'string') throw new Error('Missing task title')
      if (action === 'create') return { backendId: args.backendId, change: { action, subject, description } }
      if (Number.isSafeInteger(id)) return { backendId: args.backendId, change: { action, subject, description, id: id as number } }
    }
    if ((action === 'start' || action === 'delete' || action === 'complete' || action === 'reopen') && Number.isSafeInteger(id)) {
      return { backendId: args.backendId, change: { action, id: id as number } }
    }
    throw new Error('Invalid task edit')
  }
  if (operation === 'subagent.sidebar') {
    if (args.id === undefined) return {}
    const { id, backendId, runtimeId, parentToolCallId, revision } = args
    if (!validId(id) || !validId(backendId) || !validId(runtimeId) || !validId(parentToolCallId)) throw new Error('Missing child identity')
    return { id, backendId, runtimeId, parentToolCallId, revision: typeof revision === 'number' ? revision : undefined }
  }
  const detail = operation.endsWith('.detail')
  const keys = detail ? ['id', 'backendId', 'revision'] : operation === 'history.read' ? ['historyTarget'] : []
  if (keys.some(key => !Object.hasOwn(args, key))) throw new Error('Invalid tasks arguments')
  if (detail && (!validId(args.id) || !validId(args.backendId) || !Number.isSafeInteger(args.revision) || (args.revision as number) < 0)) throw new Error('Invalid tasks identity')
  if (operation === 'history.read') {
    const { target } = validateNativeHistoryParams('session.history.index', { target: args.historyTarget, sourceRevision: null })
    return { historyTarget: target }
  }
  return detail ? { id: args.id, backendId: args.backendId, revision: args.revision } as NativeP4TaskArgs : {}
}
function validId(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0
}
