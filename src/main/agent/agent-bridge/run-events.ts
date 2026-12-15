import { ONEIRON_TOOLS } from '../../../shared/capabilities'
import { randomUUID } from 'node:crypto'
import type { RunOperation } from '../../../shared/operations'
import type { RunStore } from '../../run-store'
import type { BackendRecord } from '../types'
import { addTokenUsage, normalizeTokenUsage } from '../utils'

interface RunOwner {
  store: RunStore
  current(): boolean
  prepareReceipt(id: string): boolean
  interrupt(runId: string): void
}

function trackNestedToolUsage(owner: RunOwner, backend: BackendRecord, event: unknown, type: string, parentId: string): void {
  if (!owner.current()) return
  const tool = event as { toolCallId?: unknown; toolName?: unknown; isError?: unknown; result?: { usage?: unknown; isError?: unknown } }
  if (typeof tool.toolCallId !== 'string' || !tool.toolCallId
    || typeof tool.toolName !== 'string') return
  const receipts = backend.nativeToolReceipts
  if (!receipts) return
  if (type === 'tool_execution_start') {
    if (receipts.has(tool.toolCallId) || !owner.prepareReceipt(tool.toolCallId)) return
    const parent = receipts.get(parentId)
    const root = parent && receipts.get(parent.rootId)
    if (!parent || !root || parent.state !== 'running' || root.state !== 'running') return
    const source = owner.store.get(parent.runId)
    if (!backend.usageBackendId || parent.backendId !== backend.usageBackendId
      || root.backendId !== backend.usageBackendId || source?.usageBackendId !== backend.usageBackendId) return
    receipts.set(tool.toolCallId, { runId: parent.runId, backendId: parent.backendId, parentId,
      rootId: parent.rootId, name: tool.toolName, state: 'running', usageConsumed: false })
    return
  }
  if (type !== 'tool_execution_end') return
  const receipt = receipts.get(tool.toolCallId)
  if (!receipt || receipt.parentId !== parentId || receipt.name !== tool.toolName
    || receipt.state === 'ended' || receipt.usageConsumed) return
  receipt.state = 'ended'
  receipt.usageConsumed = true
  const source = owner.store.get(receipt.runId)
  if (!backend.usageBackendId || receipt.backendId !== backend.usageBackendId
    || source?.usageBackendId !== backend.usageBackendId) return
  if (backend.activeRunId === receipt.runId && (tool.isError === true || tool.result?.isError === true)) {
    owner.interrupt(receipt.runId)
  }
  // SDK 1.0.4 codemode only aggregates models.* usage, not executeTool's
  // child sessions. Only known independent child/codemode usage is charged.
  // This finite run window is neither context occupancy nor a full bill.
  if (receipt.name !== ONEIRON_TOOLS.subagents && receipt.name !== 'codemode') return
  const usage = normalizeTokenUsage(tool.result?.usage)
  if (usage) owner.store.update(receipt.runId, (run) => {
    if (run.usageBackendId === backend.usageBackendId) run.usage = addTokenUsage(run.usage, usage)
  }, 'discard')
}

// A completed run goes back to the bridge for its checkpoint and listeners.
export function trackRunEvent(owner: RunOwner, backend: BackendRecord, event: unknown, type: string): RunOperation | undefined {
  const parentToolCallId = (event as { parentToolCallId?: unknown }).parentToolCallId
  if (typeof parentToolCallId === 'string' && parentToolCallId.length > 0) {
    trackNestedToolUsage(owner, backend, event, type, parentToolCallId)
    return
  }
  if (type === 'entry_appended') {
    owner.store.recordUsageEntry({ cwd: backend.cwd, sessionPath: backend.sessionPath, backendId: backend.usageBackendId }, event)
    return
  }
  if (type === 'agent_start') {
    // Local queued messages are not dispatched by Pi. dispatchPrompt reserves
    // the precise ledger ID before writing the RPC command.
    if (!backend.activeRunId) return
    owner.store.update(backend.activeRunId, (run) => {
      run.state = 'running'
      run.agentStartedAt ??= Date.now()
      run.interruptedAt = undefined
      run.error = undefined
    }, 'discard')
    return
  }

  // Manual compaction can happen after the run has settled. Invalidate the
  // displayed session's latest usage, never another project's latest run.
  // A root final belongs only to its captured start, even after settlement.
  // Timing rows describe the run; receipts prove once-only billing.
  const finalTool = type === 'tool_execution_end'
    ? event as { toolCallId?: unknown; toolName?: unknown }
    : undefined
  const finalReceipt = typeof finalTool?.toolCallId === 'string'
    ? backend.nativeToolReceipts?.get(finalTool.toolCallId)
    : undefined
  if (finalTool && (!owner.current() || !finalReceipt
    || finalReceipt.parentId || finalReceipt.name !== finalTool.toolName
    || finalReceipt.state !== 'running' || finalReceipt.usageConsumed
    || finalReceipt.backendId !== backend.usageBackendId)) return
  const runId = finalTool ? finalReceipt?.runId : backend.activeRunId ?? (type === 'compaction_end' && backend.sessionPath
    ? owner.store.list({ sessionPath: backend.sessionPath, cwd: backend.cwd, limit: 1 })[0]?.id
    : undefined)
  if (!runId) return
  const now = Date.now()

  if (type === 'message_update' || type === 'message_end') {
    const { message, usage: live } = event as { message?: { role?: unknown; usage?: unknown }; usage?: unknown }
    const final = type === 'message_end'
    if (final && message?.role !== 'assistant') return
    const usage = normalizeTokenUsage(final ? message?.usage : live)
    if (!usage) return
    owner.store.update(runId, (run) => {
      if (final) run.usage = addTokenUsage(run.usage, usage)
      run.liveUsage = final ? undefined : usage
      const contextTokens = usage.input + usage.cacheRead + usage.cacheWrite
      if (contextTokens <= 0) return
      run.contextUsagePending = false
      run.contextTokens = contextTokens
      run.contextPressure = run.contextWindow && run.contextWindow > 0
        ? contextTokens / run.contextWindow
        : undefined
    }, 'discard')
    return
  }

  if (type === 'tool_execution_start') {
    const tool = event as { toolCallId?: unknown; toolName?: unknown }
    if (typeof tool.toolCallId !== 'string' || !tool.toolCallId || typeof tool.toolName !== 'string'
      || !owner.current()) return
    // Completed objects may be reclaimed only after their IDs are archived.
    // Replay/late input stays rejected even after timing rows are evicted.
    const receipts = backend.nativeToolReceipts ??= new Map()
    const previous = receipts.get(tool.toolCallId)
    if (previous && (previous.runId !== runId || previous.backendId !== backend.usageBackendId
      || previous.name !== tool.toolName || previous.parentId || previous.state === 'ended')) return
    if (!previous && !owner.prepareReceipt(tool.toolCallId)) return
    owner.store.update(runId, (run) => {
      if (tool.toolCallId && !receipts.has(tool.toolCallId as string)
        && backend.usageBackendId && run.usageBackendId === backend.usageBackendId) {
        receipts.set(tool.toolCallId as string, { runId, backendId: backend.usageBackendId, rootId: tool.toolCallId as string,
          name: tool.toolName as string, state: 'running', usageConsumed: false })
      }
      const existing = run.tools.find((candidate) => candidate.toolCallId === tool.toolCallId)
      if (existing) {
        existing.name = tool.toolName as string
        existing.state = 'running'
        existing.startedAt = now
        existing.endedAt = undefined
        existing.durationMs = undefined
        return
      }
      run.tools.push({
        toolCallId: tool.toolCallId as string,
        name: tool.toolName as string,
        state: 'running',
        startedAt: now
      })
    }, 'discard')
    return
  }

  if (type === 'tool_execution_end') {
    const tool = event as { toolCallId?: unknown; toolName?: unknown; isError?: unknown; result?: { usage?: unknown } }
    if (typeof tool.toolCallId !== 'string') return
    // Missing/pruned source runs must never be reconstructed or reassigned.
    if (!finalReceipt) return
    finalReceipt.state = 'ended'
    finalReceipt.usageConsumed = true
    if (!backend.usageBackendId || owner.store.get(runId)?.usageBackendId !== finalReceipt.backendId) return
    if (tool.isError === true || (tool.result as { isError?: unknown } | undefined)?.isError === true) {
      owner.interrupt(runId)
    }
    owner.store.update(runId, (run) => {
      if (run.usageBackendId !== finalReceipt.backendId) return
      let timing = run.tools.find((candidate) => candidate.toolCallId === tool.toolCallId)
      if (!timing) {
        timing = {
          toolCallId: tool.toolCallId as string,
          name: typeof tool.toolName === 'string' ? tool.toolName : 'unknown',
          state: 'running',
          startedAt: now
        }
        run.tools.push(timing)
      }
      // Codemode's SDK final usage aggregates its models.* calls; subagents
      // reports child usage. Charged failures count too, not progress/nested rows.
      // Runtime totals remain separate from the complete SDK usage ledger.
      if (tool.toolName === ONEIRON_TOOLS.subagents || tool.toolName === 'codemode') {
        const usage = normalizeTokenUsage(tool.result?.usage)
        if (usage) run.usage = addTokenUsage(run.usage, usage)
      }
      timing.state = tool.isError ? 'failed' : 'completed'
      timing.isError = Boolean(tool.isError)
      timing.endedAt = now
      timing.durationMs = Math.max(0, now - timing.startedAt)
    }, 'discard')
    return
  }

  if (type === 'compaction_end') {
    const compaction = event as {
      reason?: unknown
      aborted?: unknown
      willRetry?: unknown
      errorMessage?: unknown
    }
    owner.store.update(runId, (run) => {
      const error = typeof compaction.errorMessage === 'string' ? compaction.errorMessage : undefined
      if (!compaction.aborted && !error) {
        // RPC supplies no post-compaction token count. Do not reuse the
        // pre-compaction request usage or present an invented 0% value.
        run.contextTokens = undefined
        run.contextPressure = undefined
        run.contextUsagePending = true
        run.liveUsage = undefined
      }
      run.compactions.push({
        id: randomUUID(),
        reason: typeof compaction.reason === 'string' ? compaction.reason : 'unknown',
        state: compaction.aborted ? 'aborted' : error ? 'failed' : 'completed',
        endedAt: now,
        willRetry: Boolean(compaction.willRetry),
        error
      })
      if (compaction.reason !== 'manual' && (compaction.aborted || error)) {
        run.error = error ?? '自动上下文压缩已中止，运行未继续。'
      }
    }, 'discard')
    return
  }

  if (type === 'agent_end') {
    const end = event as { messages?: Array<Record<string, unknown>>; willRetry?: boolean }
    if (end.willRetry) return
    const assistant = end.messages?.findLast((message) => message.role === 'assistant')
    const stopReason = typeof assistant?.stopReason === 'string' ? assistant.stopReason : undefined
    owner.store.update(runId, (run) => {
      run.state = 'ending'
      run.agentEndedAt = now
      run.stopReason = stopReason
      if (typeof assistant?.errorMessage === 'string') run.error = assistant.errorMessage
    }, 'discard')
    return
  }

  if (type === 'agent_settled') {
    const terminal = backend.completionState ?? 'interrupted'
    const completed = owner.store.update(runId, (run) => {
      run.state = terminal
      if (terminal === 'interrupted') run.interruptedAt = now
      run.settledAt = now
      run.liveUsage = undefined
      run.tools = run.tools.map((tool) => tool.state === 'running'
        ? { ...tool, state: 'interrupted', endedAt: now, durationMs: Math.max(0, now - tool.startedAt) }
        : tool)
    })
    backend.activeRunId = undefined
    if (terminal === 'completed' && completed) return completed
  }
}
