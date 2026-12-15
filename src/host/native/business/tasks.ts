import type { NativeBusinessContext, NativeBusinessDomain } from './types'
import { compareMetricsRuns, isRunMetricsCandidate, type RunOperation, type RunTelemetryQuery } from '../../../shared/operations'
import type { SessionTask } from '../../../shared/types'
import type { SubagentSessionList, SubagentSessionSnapshot, SubagentSessionSummary } from '../../../shared/subagent-sessions'
import { NATIVE_P4_TASK_OPERATIONS, parseNativeP4TaskArgs, type NativeP4TaskScope, type NativeP4Run, type NativeP4TaskResult, type NativeP4PersistedTaskDisplay } from '../../../shared/desktop-protocol/native-p4-tasks'

/** Composition-only ports. Implement with cached accepted facts / existing Bridge
 * reads. Never use connect/getState/history RPC or task extension factories here.
 * readTaskSnapshot is optional: supply only a branch-wide accepted task snapshot
 * whose private widget/native receipt has already been consumed and verified.
 * Undefined preserves unknown; [] is an authoritative clear.
 */
export interface NativeP4TasksPorts {
  existingScope(context: NativeBusinessContext): NativeP4TaskScope | null
  rowHistoryAllowed?(target: NativeP4PersistedTaskDisplay['target']): boolean
  /** Composition must use the existing NativeHistoryReader singleton:
   * reader.taskDisplay(context.target, () => context.assertCurrent()).
   * Optional only for complete persisted targets; never creates an SDK backend. */
  readPersistedTaskDisplay?(context: NativeBusinessContext): Promise<NativeP4PersistedTaskDisplay | undefined>
  editTask?(context: NativeBusinessContext, backendId: string, change: import('../../../shared/desktop-protocol/native-p4-tasks').TaskEdit): Promise<void>
  readTaskSnapshot?(scope: NativeP4TaskScope): { scope: NativeP4TaskScope; tasks: readonly SessionTask[] } | undefined | Promise<{ scope: NativeP4TaskScope; tasks: readonly SessionTask[] } | undefined>
  getRunTelemetry(query: RunTelemetryQuery): RunOperation[]
  getSubagentSessions(ownerId: number): SubagentSessionList
  getSubagentSession(id: string, backendId: string, ownerId: number): SubagentSessionSnapshot | null
}
const equal = (a: NativeP4TaskScope, b: NativeP4TaskScope) => a.cwd === b.cwd && a.sessionPath === b.sessionPath
  && a.sessionId === b.sessionId && a.backendId === b.backendId && a.usageBackendId === b.usageBackendId && a.revision === b.revision
const unavailable = (reason: 'scope-unverified' | 'not-retained' | 'source-unavailable'): NativeP4TaskResult => ({ status: 'unavailable', reason })
function task(task: SessionTask): SessionTask {
  return { id: task.id, title: task.title, status: task.status,
    ...(task.reason === undefined ? {} : { reason: task.reason }),
    ...(task.blockedBy?.length ? { blockedBy: [...task.blockedBy] } : {}),
    ...(task.activeForm === undefined ? {} : { activeForm: task.activeForm }),
    ...(task.description === undefined ? {} : { description: task.description }) }
}
function run(value: RunOperation): NativeP4Run {
  return { id: value.id, revision: value.revision, state: value.state, kind: value.kind,
    provider: value.provider, modelId: value.modelId, dispatchedAt: value.dispatchedAt,
    agentStartedAt: value.agentStartedAt, settledAt: value.settledAt,
    usage: { input: value.usage.input, output: value.usage.output, cacheRead: value.usage.cacheRead,
      cacheWrite: value.usage.cacheWrite, reasoning: value.usage.reasoning, total: value.usage.total, costUsd: value.usage.costUsd },
    tools: value.tools.map(tool => ({ toolCallId: tool.toolCallId, name: tool.name, state: tool.state,
      startedAt: tool.startedAt, endedAt: tool.endedAt, durationMs: tool.durationMs, isError: tool.isError })),
    toolsTruncated: false }
}
function summary(s: SubagentSessionSummary): SubagentSessionSummary {
  return { id: s.id, backendId: s.backendId, runtimeId: s.runtimeId, parentToolCallId: s.parentToolCallId,
    cwd: s.cwd, parentSessionId: s.parentSessionId, parentSessionPath: s.parentSessionPath,
    name: s.name, status: s.status, revision: s.revision, truncated: s.truncated,
    retentionRemainingMs: s.retentionRemainingMs }
}
function childDetail(detail: SubagentSessionSnapshot): SubagentSessionSnapshot {
  return { ...summary(detail), rows: detail.rows.map(row => ({ id: row.id, kind: row.kind,
    text: row.text, toolName: row.toolName, state: row.state })) }
}
function childMatches(s: SubagentSessionSummary, scope: NativeP4TaskScope) {
  return s.cwd === scope.cwd && s.parentSessionPath === scope.sessionPath && s.parentSessionId === scope.sessionId && s.backendId === scope.backendId
}
async function persistedSnapshot(ports: NativeP4TasksPorts, context: NativeBusinessContext,
  assertCurrent: () => void): Promise<NativeP4PersistedTaskDisplay | undefined> {
  const target = context.target
  if (!target?.sessionPath || !target.sessionId || !ports.readPersistedTaskDisplay) return undefined
  let display: NativeP4PersistedTaskDisplay | undefined
  try { display = await ports.readPersistedTaskDisplay({ ...context, assertCurrent }) }
  catch { assertCurrent() /* Failed history remains unknown. */ }
  assertCurrent()
  if (display && (display.status !== 'persisted-display'
    || display.target.cwd !== target.cwd || display.target.sessionPath !== target.sessionPath
    || display.target.sessionId !== target.sessionId || display.target.selectionRevision !== target.selectionRevision
    || !/^nh1:[a-f0-9]{64}$/.test(display.sourceRevision)
    || !(display.leafId === null || (typeof display.leafId === 'string' && display.leafId.length > 0)))) throw new Error('Tasks history scope changed')
  return display
}

const historyOnly = (display: NativeP4PersistedTaskDisplay): NativeP4TaskResult => ({
  status: 'persisted-display', persistedDisplay: { ...display, tasks: display.tasks.map(task) },
  taskState: 'unavailable', runsState: 'unavailable', childrenState: 'unavailable'
})

export function createNativeP4TasksDomain(ports: NativeP4TasksPorts): NativeBusinessDomain {
  let retired = false
  return {
    domain: 'tasks', operations: NATIVE_P4_TASK_OPERATIONS,
    retire() { retired = true },
    async execute(operation, raw, context): Promise<NativeP4TaskResult> {
      const args = parseNativeP4TaskArgs(operation, raw)
      const check = () => { context.assertCurrent(); if (retired) throw new Error('Tasks owner retired') }
      check()
      // The sidebar spans worktrees. Its only source is this window's retained
      // display cache, independent of the currently selected SDK conversation.
      if (operation === 'subagent.sidebar') {
        const list = ports.getSubagentSessions(context.ownerId)
        const sessions = list.sessions.filter(s => s.parentSessionPath).map(summary)
        const selected = sessions.find(s => s.id === args.id && s.backendId === args.backendId
          && s.runtimeId === args.runtimeId && s.parentToolCallId === args.parentToolCallId)
        const detail = selected && selected.revision !== args.revision
          ? ports.getSubagentSession(selected.id, selected.backendId, context.ownerId) : null
        check()
        return { revision: list.revision, sessions, readOnly: true,
          ...(detail && selected && detail.runtimeId === selected.runtimeId && detail.revision === selected.revision
            && detail.parentToolCallId === selected.parentToolCallId ? { session: childDetail(detail) } : {}) }
      }
      if (operation === 'edit') {
        if (!ports.editTask || !args.change || !args.backendId || !context.target) throw new Error('Task target unavailable')
        await ports.editTask(context, args.backendId, args.change)
        return { status: 'applied' }
      }
      if (operation === 'history.read') {
        // The envelope still owns the selected conversation lease. The separate
        // row identity only enters the existing verified, explicit-root reader.
        const target = args.historyTarget
        const source = context.target
        if (!target || !source || target.cwd !== source.cwd || target.selectionRevision !== source.selectionRevision
          || !ports.rowHistoryAllowed?.(target)) return unavailable('scope-unverified')
        const guard = () => {
          check()
          if (!ports.rowHistoryAllowed?.(target)) throw new Error('Task history trust changed')
        }
        const display = await persistedSnapshot(ports, { ...context, target }, guard)
        return display ? historyOnly(display) : unavailable('source-unavailable')
      }
      // Capture before awaiting the independent history display. No background
      // refresh, detail request or child-list read may enter the history keeper.
      const observed = ports.existingScope(context)
      const scope = observed ? { ...observed } : null
      const target = context.target
      const verified = scope && target && target.cwd === scope.cwd && target.sessionPath === scope.sessionPath
        && target.sessionId === scope.sessionId && scope.backendId && Number.isSafeInteger(scope.revision) && scope.revision >= 0
      const persistedDisplay = operation === 'snapshot' ? await persistedSnapshot(ports, context, check) : undefined
      if (!verified || !scope) return persistedDisplay ? historyOnly(persistedDisplay) : unavailable('scope-unverified')
      const recheck = () => { check(); const now = ports.existingScope(context); if (!now || !equal(now, scope)) throw new Error('Tasks scope changed') }
      recheck()
      if (operation.endsWith('.detail') && (args.backendId !== scope.backendId || args.revision !== scope.revision)) throw new Error('Stale tasks detail')
      if (operation === 'snapshot' || operation === 'run.detail') {
        const runs = ports.getRunTelemetry({ cwd: scope.cwd, sessionPath: scope.sessionPath, metricsOnly: true })
          .filter(r => r.cwd === scope.cwd && r.sessionPath === scope.sessionPath && r.sessionId === scope.sessionId
            && !!scope.usageBackendId && r.usageBackendId === scope.usageBackendId && isRunMetricsCandidate(r)).sort(compareMetricsRuns)
        recheck()
        if (operation === 'run.detail') {
          const found = runs.find(r => r.id === args.id)
          return found ? { scope, run: run(found) } : unavailable('not-retained')
        }
        const snapshot = await ports.readTaskSnapshot?.(scope)
        recheck()
        if (snapshot && !equal(scope, snapshot.scope)) return unavailable('source-unavailable')
        return { scope, taskState: snapshot ? 'available' : 'unavailable', ...(snapshot ? { tasks: snapshot.tasks.map(task) } : {}),
          runs: runs.map(run), runsState: scope.usageBackendId ? 'available' : 'unavailable', metricsWindow: 'existing-backend-only',
          ...(persistedDisplay ? { persistedDisplay: { ...persistedDisplay, tasks: persistedDisplay.tasks.map(task) } } : {}) }
      }
      // Original Bridge APIs own TTL, visibility, capacity and private receipt gates.
      const list = ports.getSubagentSessions(context.ownerId)
      recheck()
      const sessions = list.sessions.filter(s => childMatches(s, scope))
      if (operation === 'subagent.list') return { scope, revision: list.revision, sessions: sessions.map(summary), readOnly: true }
      const listed = sessions.find(s => s.id === args.id)
      if (!listed) return unavailable('not-retained')
      const detail = ports.getSubagentSession(listed.id, listed.backendId, context.ownerId)
      recheck()
      if (!detail || !childMatches(detail, scope) || detail.runtimeId !== listed.runtimeId || detail.revision !== listed.revision
        || detail.parentToolCallId !== listed.parentToolCallId) return unavailable('not-retained')
      return { scope, readOnly: true, session: childDetail(detail) }
    }
  }
}
