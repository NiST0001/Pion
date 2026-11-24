import type { SessionTask } from '../types'
import { parseNativeHistoryParams, type NativeHistoryTarget } from './native-history'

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

export const NATIVE_P4_TASK_OPERATIONS = ['snapshot', 'history.read', 'run.detail', 'subagent.list', 'subagent.detail'] as const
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
export interface NativeP4TaskArgs { id?: string; backendId?: string; revision?: number; historyTarget?: NativeHistoryTarget }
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
export type NativeP4TaskResult = NativeP4TasksSnapshot | NativeP4PersistedTasksSnapshot | NativeP4SubagentList | NativeP4SubagentDetail
  | { scope: NativeP4TaskScope; run: NativeP4Run }
  | { status: 'unavailable'; reason: 'scope-unverified' | 'not-retained' | 'source-unavailable' }

export function parseNativeP4TaskArgs(operation: string, value: unknown): NativeP4TaskArgs {
  if (!NATIVE_P4_TASK_OPERATIONS.includes(operation as NativeP4TaskOperation)
    || !value || typeof value !== 'object' || Array.isArray(value)) throw new Error('Invalid tasks request')
  const args = value as Record<string, unknown>
  const detail = operation.endsWith('.detail')
  const keys = detail ? ['id', 'backendId', 'revision'] : operation === 'history.read' ? ['historyTarget'] : []
  if (Object.keys(args).length !== keys.length || keys.some(key => !Object.hasOwn(args, key))) throw new Error('Invalid tasks arguments')
  if (detail && (!validId(args.id) || !validId(args.backendId) || !Number.isSafeInteger(args.revision) || (args.revision as number) < 0)) throw new Error('Invalid tasks identity')
  if (operation === 'history.read') {
    const { target } = parseNativeHistoryParams('session.history.index', JSON.stringify({ target: args.historyTarget, sourceRevision: null }))
    return { historyTarget: target }
  }
  return args as NativeP4TaskArgs
}
function validId(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && value.length <= 512 && !value.includes('\0')
}
