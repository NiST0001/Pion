import { ONEIRON_TOOLS } from '../../shared/capabilities'
import { createHash, randomUUID } from 'node:crypto'
import type { LiveSessionState, WireEventInput, WireMessage } from '../../shared/types'
import { jsonStringEnd } from '../../shared/json-string'
import { toolImageAt } from '../../shared/tool-images'
import { generatedImageModelInfo, generatedImageSettingsInfo } from '../../shared/image-generation'
import { plannedSubagentBatch, projectSubagentBatchResult, type SubagentBatch } from '../../shared/subagent-batches'
import { PION_TURN_TIMING_TYPE, turnTimingFromEntry, type TurnTiming } from '../../shared/conversation-timing'
import { PION_MESSAGE_IDENTITY_TYPE, parseMessageIdentity, type MessageIdentity } from '../../shared/message-identities'
import { NATIVE_USER_APPEND_ENTRY } from '../../host/native/conversation/history-live-evidence'

/** Captured by the owning bridge, never inferred from the custom receipt. */
export type LiveMessageIdentityScope = { runtimeId: string; cwd: string; sessionId: string; sessionPath: string }

import { captureSnapshotThinkingSummary, transferSnapshotThinkingSummary } from '../../shared/responses-display-summary'
import { assistantErrorKind, LIVE_ASSISTANT_ERROR } from '../../host/native/conversation/assistant-error'

export const LIVE_MAX_ROWS = 256
export const LIVE_MAX_BYTES = 4 * 1024 * 1024
const VALUE_BYTES = 32 * 1024
const RESULT_BYTES = 768 * 1024
const ROW_OVERHEAD = 1024
// Reserve space for wrappers and snapshot metadata. Charge actual identities with the row.
const MESSAGE_OVERHEAD = 16 * 1024
const STREAM_RESERVE = 32 * 1024

type TruncatedField = 'text' | 'thinking' | 'error' | 'diff' | 'outputText' | 'subagentBatch'
type Row = {
  truncatedFields?: Set<TruncatedField>
  assistantError?: string
  role: string
  id?: string
  liveMessageId?: string
  entryId?: string
  entryInputIds?: Set<string>
  identityScope?: LiveMessageIdentityScope
  identityRejected?: boolean
  receiptEntryId?: string
  nativeUserInputId?: string
  timingInputId?: string
  timingStartedAt?: number
  timingRejected?: boolean
  timing?: TurnTiming
  fingerprint?: string
  ended?: boolean
  timestamp?: unknown
  events: WireEventInput[]
  text: string
  thinking: string
  textBytes: number
  bytes: number
  streaming?: boolean
  finalResult?: boolean
  toolName?: string
  batch?: SubagentBatch
}
const object = (value: unknown): Record<string, unknown> =>
  value && typeof value === 'object' ? value as Record<string, unknown> : {}
const encodedBytes = (value: unknown): number => Buffer.byteLength(JSON.stringify(value) ?? '')
const partBytes = {
  text: encodedBytes({ type: 'text', text: '' }) - 2,
  thinking: encodedBytes({ type: 'thinking', thinking: '' }) - 2,
  omitted: encodedBytes({ type: '_pion_omitted' })
}
const timingInputId = (value: unknown): string | undefined => typeof value === 'string'
  && value.trim().length > 0 && !value.includes('\0') ? value : undefined
const safeTimestamp = (value: unknown): number | string | undefined =>
  typeof value === 'number' && Number.isFinite(value) ? value
    : typeof value === 'string' ? value : undefined
const timestampKey = (value: unknown): number | undefined => {
  const raw = safeTimestamp(value)
  const parsed = typeof raw === 'number' ? raw : typeof raw === 'string' && raw.trim()
    ? (/^\d+(?:\.\d+)?$/.test(raw) ? Number(raw) : Date.parse(raw)) : undefined
  return parsed !== undefined && Number.isFinite(parsed) && parsed > 0 ? parsed : undefined
}
// Proof only, never output identity. Retain no original image bytes or SDK objects.
const contentFingerprint = (message: Record<string, unknown>, timestamp = message.timestamp): string | undefined => {
  const clock = timestampKey(timestamp)
  if (clock === undefined || (message.role !== 'user' && message.role !== 'assistant')) return
  const parts = typeof message.content === 'string' ? [{ type: 'text', text: message.content }] : message.content
  if (!Array.isArray(parts)) return undefined
  const hash = createHash('sha256').update(`${message.role}:${clock}:`)
  for (const part of parts) {
    const p = object(part)
    const value = p.type === 'text' ? p.text : p.type === 'thinking' ? p.thinking : p.type === 'image' ? p.data : undefined
    if (typeof value !== 'string') return undefined
    hash.update(String(p.type)); hash.update(String(value.length)); hash.update(':'); hash.update(value)
    if (p.type === 'image') {
      if (typeof p.mimeType !== 'string') return undefined
      hash.update(String(p.mimeType.length)); hash.update(':'); hash.update(p.mimeType)
    }
  }
  return hash.digest('hex')
}

/** Current root turn only. Never retain SDK model/state objects or token-event queues. */
export class LiveSessionProjection {
  readonly backendId = randomUUID()
  revision = 0
  private rows: Row[] = []
  private bytes = 0
  private truncated = false
  private runActive = false
  private activity?: LiveSessionState['activity']
  private assistant?: Row
  private user?: Row
  private rowSequence = 0
  private entryOwners = new Map<string, string>()
  private retiredFingerprints = new Set<string>()
  private retiredTimingInputs = new Set<string>()
  private messageRows = new WeakMap<object, string>()
  private eventRows = new WeakMap<object, string>()
  // Keep real ownership across row eviction without imposing an instance lifetime cap.
  private sourceOwners = new Map<string, string | null>()

  private retireProof(row: Row): void {
    if (row.fingerprint) this.retiredFingerprints.add(row.fingerprint)
    if (row.timingInputId) this.retiredTimingInputs.add(row.timingInputId)
  }

  private nativeIdentity(row: Row): Record<string, string> {
    if (row.nativeUserInputId && row.receiptEntryId) {
      return { _pionEntryInputId: row.nativeUserInputId, _pionNativeEntryId: row.receiptEntryId }
    }
    const input = row.entryInputIds?.size === 1 ? row.entryInputIds.values().next().value : undefined
    const sdk = row.receiptEntryId ?? (row.timing && !row.timingRejected ? row.entryId : undefined)
    return { ...(input && !row.identityRejected && this.sourceOwners.get(input) === row.liveMessageId
      ? { _pionEntryInputId: input } : {}), ...(sdk ? { _pionNativeEntryId: sdk } : {}) }
  }

  /** Clone only the forwarded event; backend accounting consumes the untouched SDK event. */
  annotateEvent<T extends object>(input: T): T {
    const event = object(input)
    if (typeof event.parentToolCallId === 'string' && event.parentToolCallId) return input
    const id = this.eventRows.get(input)
    const row = this.rows.find((candidate) => candidate.liveMessageId === id)
    if (!row?.liveMessageId) {
      if (!Object.hasOwn(event, NATIVE_USER_APPEND_ENTRY)) return input
      const message = { ...object(event.message) }
      delete message._pionNativeEntryId
      const display = { ...event, message } as Record<PropertyKey, unknown>
      delete display[NATIVE_USER_APPEND_ENTRY]
      return display as T
    }
    const annotate = (message: unknown) => {
      const raw = { ...object(message) }
      delete raw._pionNativeEntryId
      delete raw._pionEntryInputId
      return { ...raw, ...this.nativeIdentity(row), _pionLiveMessageId: row.liveMessageId,
      ...(row.entryId ? { _pionLiveEntryId: row.entryId } : {}),
      ...(row.timingRejected ? { _pionTurnTiming: null } : row.timing ? { _pionTurnTiming: row.timing } : {}) }
    }
    if (event.type === 'entry_appended') {
      const entry = object(event.entry)
      if (entry.type === 'custom' && entry.customType === PION_TURN_TIMING_TYPE) {
        if (row.timingRejected) return { ...event, entry: { ...entry, _pionLiveMessageId: row.liveMessageId,
          _pionTurnTimingRejected: true } } as T
        if (!row.timing) return input
        return { ...event, entry: { ...entry, _pionLiveMessageId: row.liveMessageId } } as T
      }
      if (entry.type !== 'message') return input
      return { ...event, entry: { ...entry, message: annotate(entry.message) } } as T
    }
    if (event.type === 'message_start' || event.type === 'message_end') {
      const message = annotate(event.message)
      if (event.type === 'message_end') {
        const final = row.events.find(item => item.type === 'message_end')
        transferSnapshotThinkingSummary(object(object(final).message).content, object(message).content)
        if (row.assistantError !== undefined) Object.assign(message, { [LIVE_ASSISTANT_ERROR]: row.assistantError })
      }
      const display = { ...event, message } as Record<PropertyKey, unknown>
      delete display[NATIVE_USER_APPEND_ENTRY]
      return display as T
    }
    return { ...event, _pionLiveMessageId: row.liveMessageId } as T
  }

  private bind(event: Record<string, unknown>, message: Record<string, unknown>, row: Row): void {
    if (!row.liveMessageId) return
    this.eventRows.set(event, row.liveMessageId)
    this.messageRows.set(message, row.liveMessageId)
  }

  private knownRow(message: Record<string, unknown>): Row | undefined {
    const id = this.messageRows.get(message) ?? (typeof message._pionLiveMessageId === 'string' ? message._pionLiveMessageId : undefined)
    return id ? this.rows.find((row) => row.liveMessageId === id && row.role === message.role) : undefined
  }

  scope(cwd: string, sessionPath?: string) {
    return { backendId: this.backendId, revision: this.revision, cwd, ...(sessionPath ? { sessionPath } : {}) }
  }

  metadata(cwd: string, sessionPath?: string): Omit<LiveSessionState, 'events' | 'truncated'> {
    return { ...this.scope(cwd, sessionPath), ...(this.activity ? { activity: this.activity } : {}) }
  }

  // Reuse admitted tool rows, including concurrent calls and the validated batch
  // statuses. A task name, progress message or tool argument is never a phase.
  private toolActivity(): LiveSessionState['activity'] {
    const active = this.rows.filter(row => row.role === 'tool' && !row.finalResult)
    const last = active.at(-1)
    if (!last) return
    if (active.length === 1 && last.batch) {
      const tasks = last.batch.tasks
      if (tasks.some(task => task.status === 'running')) return { kind: 'delegated' }
      if (tasks.some(task => task.status === 'pending')) return { kind: 'dispatching' }
      if (tasks.every(task => task.status !== 'unknown')) return { kind: 'collecting' }
    }
    return { kind: 'tool', name: last.toolName ?? '', count: active.length }
  }

  snapshot(cwd: string, sessionPath?: string): LiveSessionState {
    const events: WireEventInput[] = []
    for (const row of this.rows) {
      const native = (event: WireEventInput, start = false): WireEventInput =>
        event.type === 'message_start' || event.type === 'message_end' ? {
          ...event, message: { ...object(event.message), ...this.nativeIdentity(row),
            ...(event.type === 'message_end' && row.assistantError !== undefined
              ? { [LIVE_ASSISTANT_ERROR]: row.assistantError } : {}),
            ...(start && row.streaming && row.truncatedFields?.size
              ? { _pionLiveTruncatedFields: [...row.truncatedFields] } : {}) }
        } as WireEventInput : event
      events.push(native(row.events[0], true))
      if (row.streaming) {
        if (row.text) events.push({ type: 'message_update', usage: undefined, assistantMessageEvent: { type: 'text_delta', delta: row.text } })
        if (row.thinking) events.push({ type: 'message_update', usage: undefined, assistantMessageEvent: { type: 'thinking_delta', delta: row.thinking } })
      }
      events.push(...row.events.slice(1).map(event => native(event)))
    }
    // Clone only the bounded projection, so a pending STATE send cannot observe later mutation.
    const cloned: WireEventInput[] = JSON.parse(JSON.stringify(events))
    for (const [index, event] of events.entries()) {
      if (event.type === 'message_end') {
        const source = object(event.message) as Record<PropertyKey, unknown>
        const target = object(object(cloned[index]).message)
        transferSnapshotThinkingSummary(source.content, target.content)
        if (typeof source[LIVE_ASSISTANT_ERROR] === 'string') Object.assign(target, { [LIVE_ASSISTANT_ERROR]: source[LIVE_ASSISTANT_ERROR] })
      }
    }
    return { ...this.metadata(cwd, sessionPath), events: cloned, ...(this.truncated ? { truncated: true } : {}) }
  }

  record(input: unknown, identityScope?: LiveMessageIdentityScope, nativeDisplay = false, assistantAppend?: MessageIdentity): void {
    const event = object(input)
    if (typeof event.parentToolCallId === 'string' && event.parentToolCallId) return
    if (Object.hasOwn(event, NATIVE_USER_APPEND_ENTRY)) {
      this.eventRows.delete(event) // An exact replay of the same object must not produce another push.
      if (nativeDisplay && event.type === 'message_start' && event.parentToolCallId == null) {
        this.recordNativeUserAppend(event, (event as Record<PropertyKey, unknown>)[NATIVE_USER_APPEND_ENTRY])
      }
      return
    }
    // Even ignored root lifecycle events advance: an awaited state must not rewind newer events.
    this.revision++
    if (nativeDisplay && event._pionSdkUserAppendSource === true
      && (event.type === 'message_start' || event.type === 'message_end') && object(event.message).role === 'user') return
    if (event.type === 'agent_start' || event.type === 'agent_settled') this.activity = undefined
    if (event.type === 'agent_settled') {
      this.runActive = false
      return
    }
    if (event.type === 'agent_start') {
      // Retry/compaction/before-settle continuation may start again without a
      // new user message. Only final SDK settlement opens the next run boundary.
      if (this.runActive) return
      this.runActive = true
      for (const row of this.rows) this.retireProof(row)
      this.rows = []; this.bytes = 0; this.assistant = undefined; this.user = undefined; this.truncated = false
      this.messageRows = new WeakMap(); this.eventRows = new WeakMap()
      return
    }
    if (event.type === 'message_start') {
      const message = object(event.message)
      if (message.role === 'assistant') this.activity = undefined
      if (message.role === 'assistant' || message.role === 'user') this.startMessage(event, message, identityScope)
      return
    }
    if (event.type === 'message_update') {
      const sub = object(event.assistantMessageEvent)
      const row = this.assistant
      if (!row?.streaming) return
      this.eventRows.set(event, row.liveMessageId!)
      if (nativeDisplay) {
        // Only the SDK block kind crosses the thinking boundary, never its contents.
        switch (sub.type) {
          case 'thinking_start': case 'thinking_delta': this.activity = { kind: 'thinking' }; break
          case 'text_start': case 'text_delta': this.activity = { kind: 'replying' }; break
          case 'toolcall_start': case 'toolcall_delta': {
            const content = object(sub.partial).content
            const part = Array.isArray(content) && typeof sub.contentIndex === 'number' ? object(content[sub.contentIndex]) : undefined
            this.activity = { kind: part?.name === ONEIRON_TOOLS.subagents ? 'briefing' : 'preparingTool' }
            break
          }
          case 'thinking_end': case 'text_end': case 'toolcall_end': case 'done': case 'error':
            this.activity = undefined
        }
      }
      if (sub.type === 'error') {
        const raw = object(sub.error)
        const error = this.message({ role: 'assistant', errorMessage: raw.errorMessage, stopReason: raw.stopReason }, VALUE_BYTES)
        this.replace(row, [row.events[0], ...row.events.slice(1).filter((e) => e.type !== 'message_update'),
          { type: 'message_update', usage: undefined, assistantMessageEvent: { type: 'error', error } }])
        return
      }
      // The SDK combines public summary chunks and private reasoning here.
      if ((sub.type !== 'text_delta' && (nativeDisplay || sub.type !== 'thinking_delta')) || typeof sub.delta !== 'string') return
      const field = sub.type === 'text_delta' ? 'text' : 'thinking'
      if (row.truncatedFields?.has(field)) return
      if (sub.delta.length > LIVE_MAX_BYTES - ROW_OVERHEAD) { this.markRow(row, field); return }
      // The replay stores one joined string per field, not one JSON string per token.
      const size = encodedBytes(sub.delta) - 2
      // Serialize only the incoming delta, never the accumulated turn on the token hot path.
      if (row.bytes + size > LIVE_MAX_BYTES - STREAM_RESERVE) { this.markRow(row, field); return }
      if (sub.type === 'text_delta') row.text += sub.delta
      else row.thinking += sub.delta
      row.textBytes += size; row.bytes += size; this.bytes += size
      this.trim(row)
      return
    }
    if (event.type === 'message_end') {
      const message = object(event.message)
      if (message.role === 'assistant' || message.role === 'user') {
        const source = message.role === 'user' ? timingInputId(message._pionTurnInputId) : undefined
        const matches = source ? this.rows.filter((row) => row.role === 'user' && row.timingInputId === source && !row.timingRejected) : []
        const row = message.role === 'user' && message._pionTurnInputId !== undefined
          ? matches.length === 1 ? matches[0] : undefined
          : this.knownRow(message) ?? (message._pionEntryInputId !== undefined
            ? this.identityLifecycleRow(message) : message.role === 'assistant' ? this.assistant : this.user)
        if (!row || row.role !== message.role || row.ended || !this.rows.includes(row)) return
        this.bind(event, message, row)
        const scope = identityScope ?? assistantAppend
        this.captureIdentitySource(message, row, scope)
        if (assistantAppend) this.recordIdentity(assistantAppend, scope)
        row.ended = true
        if (row === this.assistant) this.activity = undefined
        row.fingerprint = row.entryInputIds?.size ? undefined : contentFingerprint(message, message.timestamp ?? row.timestamp)
        const displayMessage = nativeDisplay && message.role === 'assistant' && Array.isArray(message.content)
          ? { ...message, content: message.content.filter(part => object(part).type !== 'thinking') } : message
        const safe = this.message(displayMessage, message.role === 'assistant' ? LIVE_MAX_BYTES - STREAM_RESERVE : VALUE_BYTES)
        if (nativeDisplay && row.liveMessageId) {
          if (event.parentToolCallId == null) captureSnapshotThinkingSummary(message, safe.content)
          const privateWidget = (value: Record<string, unknown>) => 'widgetKey' in value || 'widgetLines' in value
          if (message.role === 'assistant' && message.stopReason === 'error'
            && event.parentToolCallId == null && message.parentToolCallId == null
            && !privateWidget(event) && !privateWidget(message)
            && !(Array.isArray(message.content) && message.content.some(part => privateWidget(object(part))))) {
            row.assistantError = assistantErrorKind(message)
          }
        }
        row.timestamp = safeTimestamp(message.timestamp) ?? row.timestamp
        if (row.timestamp !== undefined) {
          safe.timestamp = row.timestamp
          const start = row.events[0]
          if (start.type === 'message_start') {
            row.events[0] = { ...start, message: { ...object(start.message), timestamp: row.timestamp } } as WireEventInput
          }
        }
        safe._pionLiveMessageId = row.liveMessageId
        if (row.entryId) safe._pionLiveEntryId = row.entryId
        if (row.timingRejected) safe._pionTurnTiming = null
        else if (row.timing) safe._pionTurnTiming = row.timing
        // The final message (including empty text/thinking) replaces all provisional deltas.
        this.bytes -= row.bytes
        row.text = ''; row.thinking = ''; row.textBytes = 0; row.streaming = false
        row.events = [row.events[0], { type: 'message_end', message: safe }, ...row.events.filter((e) => e.type === 'entry_appended')]
        row.bytes = ROW_OVERHEAD + encodedBytes(row.events)
        this.bytes += row.bytes; this.trim(row)
      } else if (message.role === 'toolResult' && typeof message.toolCallId === 'string') {
        const matches = this.rows.filter((r) => r.role === 'tool' && r.id === message.toolCallId)
        const row = matches.length === 1 ? matches[0] : undefined
        if (!row) {
          if (matches.length || message.toolName !== ONEIRON_TOOLS.subagents) return
          const safe = this.message(message, LIVE_MAX_BYTES - STREAM_RESERVE, true)
          const toolRow: Row = { role: 'tool', id: message.toolCallId, toolName: ONEIRON_TOOLS.subagents, finalResult: true,
            liveMessageId: `${this.backendId}:${++this.rowSequence}`,
            events: [{ type: 'message_end', message: safe }], text: '', thinking: '', textBytes: 0,
            bytes: ROW_OVERHEAD + encodedBytes(safe) }
          safe._pionLiveMessageId = toolRow.liveMessageId
          this.bind(event, message, toolRow)
          this.captureIdentitySource(message, toolRow, identityScope)
          this.add(toolRow)
          return
        }
        this.bind(event, message, row)
        this.captureIdentitySource(message, row, identityScope)
        const safe = this.toolMessage(message, row, true, nativeDisplay)
        safe._pionLiveMessageId = row.liveMessageId
        if (row.entryId) safe._pionLiveEntryId = row.entryId
        row.batch = object(safe.details).subagentBatch as SubagentBatch | undefined
        this.replace(row, [row.events[0], { type: 'message_end', message: safe }, ...row.events.filter((e) => e.type === 'entry_appended')])
        row.finalResult = true
        if (nativeDisplay) this.activity = this.toolActivity()
      }
      return
    }
    if (event.type === 'tool_execution_start' && typeof event.toolCallId === 'string') {
      if (this.rows.some((r) => r.role === 'tool' && r.id === event.toolCallId)) return
      const toolName = String(event.toolName ?? '')
      const batch = toolName === ONEIRON_TOOLS.subagents ? plannedSubagentBatch(event.args) : undefined
      const safe = { type: 'tool_execution_start', toolCallId: event.toolCallId, toolName,
        args: toolName === ONEIRON_TOOLS.subagents ? this.batchArgs(batch) : nativeDisplay ? undefined : this.boundedValue(event.args, VALUE_BYTES) } as WireEventInput
      this.add({ role: 'tool', id: event.toolCallId, liveMessageId: `${this.backendId}:${++this.rowSequence}`, toolName, batch, events: [safe], text: '', thinking: '', textBytes: 0, bytes: ROW_OVERHEAD + encodedBytes(safe) })
      if (nativeDisplay) this.activity = this.toolActivity()
      return
    }
    if (event.type === 'tool_execution_update' || event.type === 'tool_execution_end') {
      const row = this.rows.find((r) => r.role === 'tool' && r.id === event.toolCallId)
      if (!row || row.finalResult) return
      const end = event.type === 'tool_execution_end'
      const payload = this.toolMessage(object(end ? event.result : event.partialResult), row, end, nativeDisplay)
      row.batch = object(payload.details).subagentBatch as SubagentBatch | undefined
      this.replace(row, [row.events[0], { type: event.type, toolCallId: row.id!, toolName: row.toolName ?? '', ...(end ? { result: payload, isError: Boolean(event.isError) } : { partialResult: payload }) } as WireEventInput])
      if (end) row.finalResult = true
      if (nativeDisplay) this.activity = this.toolActivity()
      return
    }
    if (event.type === 'entry_appended') {
      const entry = object(event.entry); const message = object(entry.message)
      if (entry.type === 'custom') {
        if (entry.customType === PION_MESSAGE_IDENTITY_TYPE) {
          this.recordIdentity(parseMessageIdentity(entry.data), identityScope)
          return
        }
        const record = turnTimingFromEntry(entry)
        if (!record || !timingInputId(record.inputId) || !timingInputId(entry.id)) return
        const candidates = this.rows.filter((row) => row.role === 'user' && row.timingInputId === record.inputId)
        if (candidates.length !== 1) {
          for (const candidate of candidates) this.rejectTiming(candidate)
          return
        }
        const row = candidates[0]
        this.eventRows.set(event, row.liveMessageId!)
        if (row.timingRejected) return
        if (row.timingStartedAt !== record.startedAt || row.timestamp !== record.startedAt
          || (row.entryId && row.entryId !== record.userEntryId)
          || (this.entryOwners.has(record.userEntryId) && this.entryOwners.get(record.userEntryId) !== row.liveMessageId)) {
          this.rejectTiming(row)
          return
        }
        const { version: _version, inputId: _inputId, userEntryId: _entryId, ...timing } = record
        if (row.timing && JSON.stringify(row.timing) !== JSON.stringify(timing)) { this.rejectTiming(row); return }
        row.entryId = record.userEntryId
        row.timing = timing
        this.entryOwners.set(record.userEntryId, row.liveMessageId!)
        this.replace(row, row.events.map((item) => item.type === 'message_start' || item.type === 'message_end'
          ? { ...item, message: { ...object(item.message), _pionLiveEntryId: row.entryId, _pionTurnTiming: timing } } as WireEventInput : item))
        return
      }
      if (entry.type !== 'message' || typeof entry.id !== 'string' || !entry.id) return
      const explicitSource = message._pionEntryInputId !== undefined
      const row = this.appendedRow(message)
      if (!row || row.nativeUserInputId || row.identityRejected || row.role !== (message.role === 'toolResult' ? 'tool' : message.role)
        || ((explicitSource || row.entryInputIds?.size) && row.receiptEntryId !== entry.id)
        || (row.entryId && row.entryId !== entry.id)
        || (this.entryOwners.has(entry.id) && this.entryOwners.get(entry.id) !== (row.liveMessageId ?? row.id))) return
      this.bind(event, message, row)
      if (row.events.some((e) => e.type === 'entry_appended')) return
      row.entryId = entry.id
      this.entryOwners.set(entry.id, row.liveMessageId ?? row.id!)
      const timestamp = safeTimestamp(message.timestamp) ?? row.timestamp
      const identity = { role: String(message.role), ...(timestamp !== undefined ? { timestamp } : {}),
        ...(row.liveMessageId ? { _pionLiveMessageId: row.liveMessageId, _pionLiveEntryId: row.entryId } : {}),
        ...(row.role === 'tool' ? { toolCallId: row.id } : {}) } as WireMessage
      const attached = { type: 'entry_appended', entry: { type: 'message', id: entry.id,
        ...(entry.parentId === null || typeof entry.parentId === 'string' ? { parentId: entry.parentId } : {}),
        ...(typeof entry.timestamp === 'string' ? { timestamp: entry.timestamp } : {}), message: identity } } as WireEventInput
      const events = row.events.map((e) => e.type === 'message_start' || e.type === 'message_end'
        ? { ...e, message: { ...object(e.message), _pionLiveEntryId: row.entryId } } as WireEventInput : e)
      this.replace(row, [...events, attached])
    }
  }

  private appendedRow(message: Record<string, unknown>): Row | undefined {
    if (message._pionEntryInputId !== undefined) {
      const token = timingInputId(message._pionEntryInputId)
      const owner = token && this.sourceOwners.get(token)
      return owner ? this.rows.find(row => row.liveMessageId === owner) : undefined
    }
    const known = this.knownRow(message)
    if (known) return known
    // Tool results use their call ID. Only legacy messages without an exact
    // object or SDK identity need to hash content, never a tool's output.
    const tool = message.role === 'toolResult'
    const proof = tool ? undefined : contentFingerprint(message)
    if (!tool && (!proof || this.retiredFingerprints.has(proof))) return
    const matches = this.rows.filter(row => !row.identityRejected && !row.entryInputIds?.size
      && (tool ? row.role === 'tool' && row.id === message.toolCallId : row.fingerprint === proof))
    return matches.length === 1 ? matches[0] : undefined
  }

  private recordNativeUserAppend(event: Record<string, unknown>, entry: unknown): void {
    const message = object(event.message)
    const entryId = timingInputId(entry)
    const inputId = timingInputId(message._pionEntryInputId)
    if (message.role !== 'user' || !entryId || !inputId
      || this.sourceOwners.has(inputId) || this.entryOwners.has(entryId)) return
    this.revision++
    this.startMessage(event, message, undefined, { entryId, inputId })
  }

  private startMessage(event: Record<string, unknown>, message: Record<string, unknown>, scope?: LiveMessageIdentityScope,
    append?: { entryId: string; inputId: string }): void {
    const timestamp = safeTimestamp(message.timestamp)
    // Keep the proof-based identity bounded just like the ordinary row key.
    const liveMessageId = append ? `${this.backendId}:user:${createHash('sha256').update(append.inputId).digest('hex')}`
      : `${this.backendId}:${++this.rowSequence}`
    if (append) {
      // Already proven by the SDK append: reserve both IDs for this producer.
      // No subsequent lifecycle or custom receipt may claim this input.
      this.sourceOwners.set(append.inputId, null)
      this.entryOwners.set(append.entryId, liveMessageId)
    }
    const safe = message.role === 'assistant'
      ? { role: 'assistant', timestamp, content: [] } as WireMessage
      : this.message(message, append ? LIVE_MAX_BYTES - STREAM_RESERVE : VALUE_BYTES)
    if (timestamp !== undefined) safe.timestamp = timestamp
    safe._pionLiveMessageId = liveMessageId
    const source = message.role === 'user' ? timingInputId(message._pionTurnInputId) : undefined
    const collisions = source ? this.rows.filter((row) => row.timingInputId === source) : []
    const retired = source !== undefined && this.retiredTimingInputs.has(source)
    for (const collision of collisions) this.rejectTiming(collision)
    if (retired || collisions.length > 0) safe._pionTurnTiming = null
    const events: WireEventInput[] = [{ type: 'message_start', message: safe }]
    const row: Row = { role: String(message.role), liveMessageId, timestamp,
      ...(append ? { nativeUserInputId: append.inputId, entryId: append.entryId, receiptEntryId: append.entryId, ended: true }
        : { fingerprint: message._pionEntryInputId === undefined ? contentFingerprint(message) : undefined }),
      ...(source ? { timingInputId: source, timingStartedAt: typeof message.timestamp === 'number' ? message.timestamp : undefined,
        timingRejected: retired || collisions.length > 0 } : {}),
      events, text: '', thinking: '', textBytes: 0, bytes: ROW_OVERHEAD + encodedBytes(events), streaming: message.role === 'assistant' }
    if (row.streaming) this.assistant = row
    else if (!append) this.user = row
    this.bind(event, message, row)
    if (!append) this.captureIdentitySource(message, row, scope)
    this.add(row)
  }

  private identityLifecycleRow(message: Record<string, unknown>): Row | undefined {
    const token = timingInputId(message._pionEntryInputId)
    const owner = token ? this.sourceOwners.get(token) : undefined
    const candidates = this.rows.filter((row) => row.role === message.role && !row.ended)
    // A second SDK object may introduce a second token. Only an unambiguous open
    // lifecycle admits it; never select the nearest/latest equal-role row.
    return candidates.find((row) => row.liveMessageId === owner)
      ?? (candidates.length === 1 ? candidates[0] : undefined)
  }

  private sameIdentityScope(a: LiveMessageIdentityScope | undefined, b: LiveMessageIdentityScope | undefined): boolean {
    return !!a && !!b && a.runtimeId === b.runtimeId && a.cwd === b.cwd
      && a.sessionId === b.sessionId && a.sessionPath === b.sessionPath
  }

  private captureIdentitySource(message: Record<string, unknown>, row: Row, scope?: LiveMessageIdentityScope): void {
    const token = timingInputId(message._pionEntryInputId)
    if (!token) {
      if (message._pionEntryInputId !== undefined) this.rejectIdentity(row)
      return
    }
    const owner = this.sourceOwners.get(token)
    if (this.sourceOwners.has(token) && owner !== row.liveMessageId) {
      this.sourceOwners.set(token, null)
      const previous = this.rows.find((candidate) => candidate.liveMessageId === owner)
      if (previous) this.rejectIdentity(previous)
      this.rejectIdentity(row)
      return
    }
    this.sourceOwners.set(token, row.liveMessageId!)
    const tokens = row.entryInputIds ??= new Set()
    if ((!tokens.has(token) && tokens.size >= 2)
      || (row.identityScope && !this.sameIdentityScope(row.identityScope, scope))) {
      this.rejectIdentity(row)
      return
    }
    tokens.add(token)
    if (scope && !row.identityScope) row.identityScope = { ...scope }
  }

  private recordIdentity(receipt: MessageIdentity | undefined, scope?: LiveMessageIdentityScope): void {
    if (!receipt || !this.sameIdentityScope(receipt, scope)) return
    const owner = this.sourceOwners.get(receipt.inputId)
    if (!owner) return
    const candidates = this.rows.filter((row) => row.entryInputIds?.has(receipt.inputId))
    if (candidates.length !== 1) return
    const row = candidates[0]
    if (row.identityRejected || owner !== row.liveMessageId || !this.sameIdentityScope(row.identityScope, scope)) return
    const entryOwner = this.entryOwners.get(receipt.entryId)
    if (row.role !== (receipt.role === 'toolResult' ? 'tool' : receipt.role)
      || (row.entryId && row.entryId !== receipt.entryId)
      || (entryOwner && entryOwner !== row.liveMessageId)) {
      this.rejectIdentity(row)
      return
    }
    this.entryOwners.set(receipt.entryId, row.liveMessageId!)
    if (row.receiptEntryId === receipt.entryId) return
    row.receiptEntryId = receipt.entryId
    row.entryId = receipt.entryId
    // A receipt updates display metadata only. Never replay a message, synthesize
    // entry_appended, or retain custom data in the public message/accounting stream.
    this.replace(row, row.events.map((event) => event.type === 'message_start' || event.type === 'message_end'
      ? { ...event, message: { ...object(event.message), _pionLiveEntryId: receipt.entryId } } as WireEventInput : event))
  }

  private rejectIdentity(row: Row): void {
    row.identityRejected = true
    if (!row.receiptEntryId) return
    if (row.entryId === row.receiptEntryId && !row.timing) row.entryId = undefined
    row.receiptEntryId = undefined
    this.replace(row, row.events.filter((event) => event.type !== 'entry_appended' || object(event.entry).type !== 'message')
      .map((event) => {
        if ((event.type !== 'message_start' && event.type !== 'message_end') || row.entryId) return event
        const message = { ...object(event.message) }
        delete message._pionLiveEntryId
        return { ...event, message } as WireEventInput
      }))
  }

  private rejectTiming(row: Row): void {
    row.timingRejected = true
    row.timing = undefined
    this.replace(row, row.events.map((event) => event.type === 'message_start' || event.type === 'message_end'
      ? { ...event, message: { ...object(event.message), _pionTurnTiming: null } } as WireEventInput : event))
  }

  private add(row: Row): void { this.rows.push(row); this.bytes += row.bytes; this.trim(row) }
  private replace(row: Row, events: WireEventInput[]): void {
    this.bytes -= row.bytes; row.events = events; row.bytes = ROW_OVERHEAD + encodedBytes(events) + row.textBytes; this.bytes += row.bytes; this.trim(row)
  }
  private trim(protectedRow: Row): void {
    while (this.rows.length > LIVE_MAX_ROWS || this.bytes > LIVE_MAX_BYTES) {
      let index = this.rows.findIndex((r) => r !== protectedRow && r !== this.assistant)
      if (index < 0) index = this.rows.findIndex((r) => r !== this.assistant)
      if (index < 0) {
        // Never pop the start/final event: it is the row's replay identity.
        const row = this.assistant ?? protectedRow
        const attachment = row.events.findIndex((e) => e.type === 'entry_appended')
        if (attachment >= 0) {
          const [event] = row.events.splice(attachment, 1)
          const size = encodedBytes(event) + 1
          row.bytes -= size; this.bytes -= size
        } else if (row.streaming && (row.thinking || row.text)) {
          // A bounded provisional error may arrive after a nearly full stream.
          const excess = this.bytes - (LIVE_MAX_BYTES - STREAM_RESERVE)
          const oldSize = row.textBytes
          const keep = (value: string): string => value.slice(0, Math.max(0, value.length - Math.max(1, excess))).replace(/[\uD800-\uDBFF]$/, '')
          if (row.thinking) { row.thinking = keep(row.thinking); this.markRow(row, 'thinking') }
          else { row.text = keep(row.text); this.markRow(row, 'text') }
          row.textBytes = encodedBytes(row.text) + encodedBytes(row.thinking) - 4
          const reclaimed = oldSize - row.textBytes
          row.bytes -= reclaimed; this.bytes -= reclaimed
        } else {
          // The remaining replay identity is indivisible.
          break
        }
        this.truncated = true
        continue
      }
      const [removed] = this.rows.splice(index, 1); this.bytes -= removed.bytes; this.truncated = true
      this.retireProof(removed)
    }
  }

  private markRow(row: Row, field: TruncatedField): void {
    this.truncated = true
    ;(row.truncatedFields ??= new Set()).add(field)
    // Annotation bytes are covered by ROW_OVERHEAD, never by the delta budget.
  }

  private toolMessage(raw: Record<string, unknown>, row: Row, final: boolean, native: boolean): WireMessage {
    // Native STATE replays tool identity and lifecycle. Output belongs to the
    // original live receipt or history row; no cached argument/image replay.
    if (native && row.toolName !== ONEIRON_TOOLS.subagents) {
      return { role: 'toolResult', timestamp: safeTimestamp(raw.timestamp),
        toolName: typeof raw.toolName === 'string' ? raw.toolName : undefined,
        toolCallId: typeof raw.toolCallId === 'string' ? raw.toolCallId : undefined,
        isError: typeof raw.isError === 'boolean' ? raw.isError : undefined,
        content: typeof raw.content === 'string' || Array.isArray(raw.content) ? [] : undefined }
    }
    const budget = row.toolName === ONEIRON_TOOLS.subagents ? LIVE_MAX_BYTES - STREAM_RESERVE - encodedBytes(row.events[0])
      : final ? RESULT_BYTES : VALUE_BYTES
    return this.message({ ...raw, role: 'toolResult' }, budget, final, row.toolName, row.batch)
  }

  private batchArgs(batch: SubagentBatch | undefined): unknown {
    return batch ? { tasks: batch.tasks.map(({ name }) => ({ name })) } : {}
  }

  private message(raw: Record<string, unknown>, budget: number, images = false, knownToolName?: string, knownBatch?: SubagentBatch): WireMessage {
    const result: WireMessage = { role: String(raw.role ?? ''), ...(safeTimestamp(raw.timestamp) !== undefined ? { timestamp: safeTimestamp(raw.timestamp) } : {}), ...(typeof raw.toolCallId === 'string' ? { toolCallId: raw.toolCallId } : {}), ...(typeof raw.isError === 'boolean' ? { isError: raw.isError } : {}) }
    let remaining = budget - MESSAGE_OVERHEAD
    const total = object(object(raw.usage).cost).total
    if (raw.role === 'assistant' && typeof total === 'number' && Number.isFinite(total) && total >= 0) {
      const usage = { cost: { total } }
      const bytes = encodedBytes({ usage })
      if (bytes <= remaining) { result.usage = usage; remaining -= bytes }
    }
    const fields = new Set<TruncatedField>()
    // Only a standard tool name or this exact captured tool-call row establishes provenance.
    const toolName = knownToolName ?? raw.toolName
    if (raw.role === 'toolResult' && toolName === ONEIRON_TOOLS.subagents
      && (raw.toolName === undefined || raw.toolName === toolName)) {
      let batch = projectSubagentBatchResult(raw.details, knownBatch, images)
      let size = batch ? encodedBytes({ subagentBatch: batch }) : 0
      if (batch && size > remaining) {
        this.truncated = true
        // Only actual snapshot budget loss, never missing/invalid native metadata.
        if (batch.tasks.some((task) => task.summary !== undefined)) fields.add('subagentBatch')
        batch = { version: 1, tasks: batch.tasks.map(({ index, name, status, summary, summaryTruncated }) => ({
          index, name, status, ...(summary !== undefined || summaryTruncated ? { summaryTruncated: true } : {})
        })) }
        size = encodedBytes({ subagentBatch: batch })
      }
      if (batch && size <= remaining) {
        result.details = { subagentBatch: batch }
        remaining = Math.min(remaining - size, (images ? RESULT_BYTES : VALUE_BYTES) - MESSAGE_OVERHEAD)
      } else if (batch) {
        this.truncated = true
        fields.add('subagentBatch')
      }
    }
    const contentField = raw.role === 'toolResult' ? 'outputText' : 'text'
    const text = (value: unknown, field: TruncatedField = contentField): string => {
      if (typeof value !== 'string' || value === '') return ''
      const size = value.length <= remaining ? encodedBytes(value) : remaining + 1
      if (size <= remaining) { remaining -= size; return value }
      this.truncated = true
      fields.add(field)
      const shortened = value.slice(0, jsonStringEnd(value, 0, remaining - 2))
      remaining -= encodedBytes(shortened); return shortened
    }
    if (typeof raw.content === 'string') result.content = text(raw.content)
    else if (Array.isArray(raw.content)) {
      result.content = []
      // Pay for the actual part shells, including empty fields and omitted image slots.
      // Ordinary wrappers fit in the existing message reserve.
      let reserve = MESSAGE_OVERHEAD - ROW_OVERHEAD
      const showImages = images && toolName !== ONEIRON_TOOLS.subagents
      for (let index = 0; index < raw.content.length; index++) {
        const p = object(raw.content[index])
        const wrapper = p.type === 'text' ? partBytes.text + (p.text ? 0 : 2)
          : p.type === 'thinking' ? partBytes.thinking + (p.thinking ? 0 : 2)
          : showImages ? partBytes.omitted : 0
        if (wrapper) {
          const charge = wrapper + Number(result.content.length > 0)
          const extra = Math.max(0, charge - reserve)
          reserve = Math.max(0, reserve - charge)
          if (extra > Math.max(0, remaining)) {
            this.truncated = true
            if (p.type === 'text' && typeof p.text === 'string' && p.text) fields.add(contentField)
            if (p.type === 'thinking' && typeof p.thinking === 'string' && p.thinking) fields.add('thinking')
            continue
          }
          remaining -= extra
        }
        if (p.type === 'text') result.content.push({ type: 'text', text: text(p.text) })
        else if (p.type === 'thinking') result.content.push({ type: 'thinking', thinking: text(p.thinking, 'thinking') })
        else if (raw.role === 'assistant' && p.type === 'toolCall' && p.name === ONEIRON_TOOLS.subagents
          && typeof p.id === 'string') {
          const call = { type: 'toolCall', id: p.id, name: ONEIRON_TOOLS.subagents, arguments: this.batchArgs(plannedSubagentBatch(p.arguments)) }
          const size = encodedBytes(call) + Number(result.content.length > 0)
          if (size <= remaining) { remaining -= size; result.content.push(call) }
          else this.truncated = true
        }
        else if (showImages) {
          const image = p.type === 'image' ? toolImageAt(p, index) : undefined
          const size = image ? encodedBytes(image) - partBytes.omitted : 0
          if (image && size <= remaining) {
            remaining -= size
            result.content.push(image as unknown as Record<string, unknown> & { type: string })
          } else {
            if (image) this.truncated = true
            // No raw rejected payload; retain only its slot, not its type/data.
            result.content.push({ type: '_pion_omitted' })
          }
        }
        // User originals are deliberately not retained; renderer preserves cached attachments.
      }
    }
    if (typeof raw.errorMessage === 'string') result.errorMessage = text(raw.errorMessage, 'error')
    if (typeof raw.stopReason === 'string') result.stopReason = raw.stopReason
    if (typeof raw.toolName === 'string') result.toolName = raw.toolName
    if (images && toolName !== ONEIRON_TOOLS.subagents) {
      const generated = object(object(raw.details).imageGeneration)
      const model = generatedImageModelInfo(generated)
      const settings = generatedImageSettingsInfo(generated)
      const metadata: Record<string, unknown> = {}
      if (model) {
        metadata.provider = 'openai-codex'; metadata.version = generated.version
        // v1.model is only the request alias, just like v2.requestedModel.
        metadata[generated.version === 1 ? 'model' : 'requestedModel'] = model.requestedModel
        metadata.resolvedModel = null
      }
      if (settings) {
        for (const key of ['operation', 'requestedSize', 'requestedQuality', 'referenceCount'] as const) {
          if (settings[key] !== undefined) metadata[key] = settings[key]
        }
        if (settings.savedWidth !== undefined) metadata.width = settings.savedWidth
        if (settings.savedHeight !== undefined) metadata.height = settings.savedHeight
        if (settings.savedByteLength !== undefined) metadata.byteLength = settings.savedByteLength
      }
      // Existing tool-result output path only; never references or input metadata.
      if (typeof generated.path === 'string') metadata.path = generated.path
      const details: Record<string, unknown> = {}
      if (typeof object(raw.details).diff === 'string') details.diff = text(object(raw.details).diff, 'diff')
      if (Object.keys(metadata).length) details.imageGeneration = metadata
      if (Object.keys(details).length) result.details = details
    }
    if (fields.size) result._pionLiveTruncatedFields = [...fields]
    return result
  }

  private boundedValue(value: unknown, budget: number): unknown {
    let nodes = 0, remaining = budget
    const charge = (bytes: number) => {
      if (bytes > remaining) { this.truncated = true; return false }
      remaining -= bytes
      return true
    }
    const visit = (input: unknown, depth: number): unknown => {
      if (++nodes > 256 || depth > 5) { this.truncated = true; return }
      if (input === null || typeof input === 'boolean' || typeof input === 'number' || typeof input === 'string') {
        const bytes = typeof input === 'string' && input.length > remaining ? input.length : encodedBytes(input)
        return charge(bytes) ? input : undefined
      }
      if (!input || typeof input !== 'object' || !charge(2)) return
      if (Array.isArray(input)) {
        const output: unknown[] = []
        for (const item of input) {
          if (nodes >= 256) { this.truncated = true; break }
          if (output.length && !charge(1)) break
          const next = visit(item, depth + 1)
          if (next === undefined && !charge(4)) break
          output.push(next ?? null)
        }
        return output
      }
      const output: Record<string, unknown> = {}
      let comma = 0
      for (const key in input) {
        if (!Object.hasOwn(input, key)) continue
        // Intentional redaction is independent of the replay budget.
        if (/^(?:data|base64|image|images|image_url|referenced_image_paths|mask|apiKey|api_key|authorization|access_token|refresh_token)$/i.test(key)) continue
        if (nodes >= 256) { this.truncated = true; break }
        const before = remaining
        if (!charge(encodedBytes(key) + 1 + comma)) continue
        const next = visit(object(input)[key], depth + 1)
        if (next === undefined) { remaining = before; continue }
        Object.defineProperty(output, key, { value: next, enumerable: true })
        comma = 1
      }
      return output
    }
    return visit(value, 0)
  }
}
