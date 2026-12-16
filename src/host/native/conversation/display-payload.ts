import { objectRecord } from './object-record'
import { isAbsolute } from 'node:path'
import { ASSISTANT_ERROR, historyAssistantErrors, LIVE_ASSISTANT_ERROR } from './assistant-error'
import { NATIVE_FILE_CHANGE } from '../../../shared/desktop-protocol/native-file-change'
import { NATIVE_TOOL_INPUT, NATIVE_TOOL_OUTPUT, NATIVE_TOOL_SUMMARY } from '../../../shared/desktop-protocol/native-tool-summary'
import { IPC_EVENTS } from '../../../shared/ipc'
import { NATIVE_THINKING_SUMMARY, type NativeThinkingSummary } from '../../../shared/desktop-protocol/native-thinking-summary'
import { snapshotThinkingSummary } from '../../../shared/responses-display-summary'
import { liveToolSummary } from './tool-summary'
import { fileChangeForToolResult, isFileChangeHistoryPage } from './history-file-changes'
import { currentHistoryImages, encodedHistoryPages } from './history-transfer'
import type { historyToolSummary } from './tool-summary'
import type { WireEntry } from '../../../shared/types'
import { NATIVE_TOOL_IMAGES } from '../../../shared/desktop-protocol/native-tool-images'
import { NATIVE_USER_IMAGES } from '../../../shared/desktop-protocol/native-user-images'
import { nativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { validateNativeRemoteResourceParams } from '../../../shared/desktop-protocol/native-remote-resources'
import { validateNativeQueuePreviewParams } from '../../../shared/desktop-protocol/native-queue'
import { validateNativeAttachmentPreviewParams } from '../../../shared/desktop-protocol/native-attachment-preview'

/** G1 display projection only: SDK/RunStore originals and their identities remain
 * untouched. Text clipping is explicit and local to the object owning the field.
 * Native consumers must propagate the receipt through content parts/snapshots;
 * a clipped final is display-only, while an actual empty final stays authoritative.
 */
/** Only the SDK's reported assistant USD estimate crosses the display wire. */
export function assistantCostUsage(message: unknown): { cost: { total: number } } | undefined {
  if (!objectRecord(message) || message.role !== 'assistant' || message.parentToolCallId != null
    || privateWidget(message) || Array.isArray(message.content) && message.content.some(part => objectRecord(part) && privateWidget(part))
    || !objectRecord(message.usage) || !objectRecord(message.usage.cost)) return
  const total = message.usage.cost.total
  return typeof total === 'number' && Number.isFinite(total) && total >= 0 ? { cost: { total } } : undefined
}

export const NATIVE_DISPLAY_TRUNCATION = '_pionDisplayTruncation'
export const NATIVE_QUEUE_DISPLAY_TRUNCATION = '_pionQueueDisplayTruncation'
const QUEUE_SUMMARY_POINTS = 160 // Match the Rust queue summary before the ellipsis.
const ELLIPSIS = '…'
const privateReasoningTypes = /^(?:thinking(?:_(?:start|delta|end))?|redacted_thinking|analysis|reasoning(?:_text)?|summary_text|response\.reasoning(?:_.*)?)$/
const privateReasoningKeys = new Set(['thinking', 'thinkingSignature', 'textSignature', 'signature', 'analysis', 'reasoning', 'reasoning_content', 'encrypted_content', 'redacted_thinking'])
const fail = (): never => { throw new Error('Invalid native display payload') }

type PreviewMethod = 'attachments.preview' | 'queue.preview' | 'generated.preview' | 'resources.preview'
/** The second argument comes only from the actual successful request dispatch,
 * never from an event, response value, or any flag carried by the payload. */
export type NativeDisplaySuccessMethod = PreviewMethod | 'session.history.page' | 'session.state' | 'session.list' | 'business.git.readConflict'
export function nativeDisplayPayload(value: unknown, successfulMethod?: NativeDisplaySuccessMethod, includeHistoryImages = true): unknown {
  if (successfulMethod === 'session.history.page' && objectRecord(value) && value.kind === 'response'
    && value.ok === true && objectRecord(value.value)) {
    const encoded = encodedHistoryPages.get(value.value)
    if (encoded) {
      const json = includeHistoryImages && encoded.withImages && currentHistoryImages(value.value) ? encoded.withImages : encoded.plain
      return { ...value, value: JSON.parse(json) }
    }
  }
  return projectDisplay(value, successfulMethod).output
}

/** Reader-only projection over its whitelisted SDK slot and private receipts. */
export function projectHistoryRow(row: WireEntry, summary?: HistoryRowSummary) {
  return projectDisplay(row, 'session.history.page', { row, summary })
}

type HistoryRowSummary = NonNullable<ReturnType<typeof historyToolSummary>>
function projectDisplay(value: unknown, successfulMethod?: NativeDisplaySuccessMethod,
  historyRow?: { row: WireEntry; summary?: HistoryRowSummary }) {
  if (objectRecord(value) && (successfulMethod === 'session.list' && value.kind === 'response' && value.ok === true
    || value.kind === 'event' && value.channel === IPC_EVENTS.AgentSessions) && Array.isArray(value.value)) {
    value = { ...value, value: value.value.map(sessionListRow) }
  }
  const preview = successfulMethod === 'attachments.preview' || successfulMethod === 'queue.preview' || successfulMethod === 'generated.preview'
    || successfulMethod === 'resources.preview' ? successfulMethod : undefined
  if (preview) validatePreviewResponse(value, preview)
  const page = !preview && objectRecord(value) && value.kind === 'response' && value.ok === true
    && objectRecord(value.value) ? value.value : undefined
  const conflictPayload = successfulMethod === 'business.git.readConflict' && page?.domain === 'git'
    && page.operation === 'readConflict' && objectRecord(page.payload) ? page.payload : undefined
  const history = historyRow || page && isFileChangeHistoryPage(page)
  const liveEvent = objectRecord(value) && value.kind === 'event' && value.channel === IPC_EVENTS.AgentEvent
    && objectRecord(value.value) ? value.value : undefined
  const thinking = new Map<object, NativeThinkingSummary>()
  const costs = new Map<object, { cost: { total: number } }>()
  const addCost = (message: unknown) => {
    const usage = assistantCostUsage(message)
    if (usage && objectRecord(message)) costs.set(message, usage)
  }
  const errors = new Map<object, string>()
  const addLiveError = (event: Record<string, unknown>, scope: Record<string, unknown>) => {
    const message = event.message
    if (event.type !== 'message_end' || event.parentToolCallId != null || privateWidget(event)
      || !objectRecord(message) || message.role !== 'assistant' || message.stopReason !== 'error'
      || typeof message._pionLiveMessageId !== 'string'
      || !message._pionLiveMessageId.startsWith(`${scope.backendId}:`)
      || message.parentToolCallId != null || privateWidget(message)
      || (Array.isArray(message.content) && message.content.some(part => objectRecord(part) && privateWidget(part)))) return
    const kind = (message as Record<PropertyKey, unknown>)[LIVE_ASSISTANT_ERROR]
    if (typeof kind === 'string') errors.set(message, kind)
  }
  const addThinking = (message: unknown, read: (message: Record<string, unknown>) => NativeThinkingSummary | undefined) => {
    if (!objectRecord(message) || message.role !== 'assistant') return
    const summary = read(message)
    if (summary) thinking.set(message, summary)
  }
  if (historyRow) {
    addThinking(historyRow.row.message, message => snapshotThinkingSummary(message.content))
    addCost(historyRow.row.message)
  }
  if (successfulMethod === 'session.history.page' && page && history && objectRecord(page.page) && Array.isArray(page.page.entries)) {
    for (const entry of page.page.entries) if (objectRecord(entry) && entry.type === 'message') {
      addThinking(entry.message, message => snapshotThinkingSummary(message.content))
      addCost(entry.message)
    }
  }
  const session = successfulMethod === 'session.state' ? page
    : objectRecord(value) && value.kind === 'event' && value.channel === IPC_EVENTS.AgentState && objectRecord(value.value) ? value.value : undefined
  if (session && validLiveScope(session.liveState) && session.sessionFile === session.liveState.sessionPath
    && Array.isArray(session.liveState.events)) {
    const scope = session.liveState
    for (const event of session.liveState.events) if (objectRecord(event) && event.type === 'message_end') {
      if (event.parentToolCallId == null) {
        addThinking(event.message, message => messageId(message, scope) ? snapshotThinkingSummary(message.content) : undefined)
        if (objectRecord(event.message) && messageId(event.message, scope)) addCost(event.message)
      }
      addLiveError(event, scope)
    }
  }
  if (liveEvent?.type === 'message_end' && liveEvent.parentToolCallId == null && validLiveScope(liveEvent._pionLive)) {
    const scope = liveEvent._pionLive
    addThinking(liveEvent.message, message => messageId(message, scope) ? snapshotThinkingSummary(message.content) : undefined)
    if (objectRecord(liveEvent.message) && messageId(liveEvent.message, scope)) addCost(liveEvent.message)
    addLiveError(liveEvent, liveEvent._pionLive)
  }
  const visit = (input: unknown, queueSnapshot = false, onQueueClip?: () => void, messageContent = false): unknown => {
    if (input === null || typeof input === 'string' || typeof input === 'boolean'
      || typeof input === 'number' && Number.isFinite(input)) return input
    if (typeof input !== 'object') return fail()
    if (Array.isArray(input)) {
      // JSON arrays retain absent/undefined members as null; object optionals
      // remain omitted below. Preserve the exact indices and cardinality.
      return Array.from(input, item => {
        if (onQueueClip && typeof item === 'string') {
          let end = 0, remaining = QUEUE_SUMMARY_POINTS
          for (const point of item) {
            if (!remaining--) break
            end += point.length
          }
          if (end === item.length) return item
          onQueueClip()
          return item.slice(0, end) + ELLIPSIS
        }
        if (messageContent && (!objectRecord(item) || item.redacted === true
          || (item.type !== 'text' && item.type !== 'image' && item.type !== 'toolCall'))) {
          return { type: '_pion_omitted' }
        }
        return visit(item ?? null)
      })
    }
    const raw = input as Record<string, unknown>
    if (raw === conflictPayload) return raw
    // Receipts are minted by this projection only, even on redacted images.
    if (Object.hasOwn(raw, NATIVE_DISPLAY_TRUNCATION) || Object.hasOwn(raw, NATIVE_QUEUE_DISPLAY_TRUNCATION)) return fail()
    // Drop the whole opaque image payload, including nested/unknown properties.
    const object = raw.type === 'compaction_start' || raw.type === 'compaction_end' ? compactionEventDisplay(raw)
      : typeof raw.type === 'string' && privateReasoningTypes.test(raw.type) ? { type: '_pion_omitted' }
      : raw.type === 'image' ? imageSlot(raw.mimeType)
      : raw.type === 'toolCall' ? { type: 'toolCall', id: stringField(raw.id), name: stringField(raw.name) }
        : raw.role === 'toolResult' ? toolResultDisplay(raw)
          : raw.type === 'tool_execution_start' || raw.type === 'tool_execution_end' || raw.type === 'tool_execution_update'
            ? toolExecutionDisplay(raw)
            : raw.type === 'toolcall_start' || raw.type === 'toolcall_delta' || raw.type === 'toolcall_end'
              ? { type: raw.type, contentIndex: numberField(raw.contentIndex), partial: raw.partial }
              : historySlotDisplay(raw)
    const output: Record<string, unknown> = {}
    const queueFields: string[] = []
    const isQueue = (raw.type === 'queue_update' || queueSnapshot)
      && Array.isArray(raw.steering) && Array.isArray(raw.followUp)
    const message = raw.role === 'assistant' || raw.role === 'user'
    for (const [key, item] of Object.entries(object)) {
      // Match JSON's treatment of absent optional object properties.
      if (item === undefined || key === ASSISTANT_ERROR || key === 'errorMessage' || key === 'finalError'
        || (raw.type === 'message_update' && key === 'assistantMessageEvent'
          && objectRecord(item) && item.type === 'error')
        || key === NATIVE_FILE_CHANGE || key === NATIVE_USER_IMAGES || key === NATIVE_TOOL_SUMMARY || key === NATIVE_TOOL_OUTPUT
        || key === NATIVE_TOOL_IMAGES || key === NATIVE_TOOL_INPUT || key === NATIVE_THINKING_SUMMARY
        || (message || raw.type === 'text') && privateReasoningKeys.has(key)
        || key === '_pionTurnInputId' && (raw.role === 'user' || raw.role === 'assistant')) continue
      // New cost metadata has one public scalar; older token-only wire shapes
      // retain their existing treatment for compatibility.
      const costUsage = message && key === 'usage' && objectRecord(item) && Object.hasOwn(item, 'cost')
      if (costUsage && !costs.has(raw)) continue
      const projected = costUsage ? costs.get(raw) : item
      let queueClipped = false
      const queueClip = isQueue && (key === 'steering' || key === 'followUp') ? () => { queueClipped = true } : undefined
      Object.defineProperty(output, key, {
        value: visit(projected, key === 'queuedMessages', queueClip, message && key === 'content'), enumerable: true
      })
      if (queueClipped) queueFields.push(key)
    }
    if (queueFields.length) output[NATIVE_QUEUE_DISPLAY_TRUNCATION] = {
      version: 1, displayOnly: true, truncated: true, fields: queueFields
    }
    const change = !historyRow && history && raw.role === 'toolResult' && raw.isError === false && fileChangeForToolResult(raw)
    if (change) {
      output[NATIVE_FILE_CHANGE] = change
    }
    const summary = raw.role === 'toolResult' && raw === historyRow?.row.message ? historyRow.summary : undefined
    const live = raw === liveEvent ? liveToolSummary(raw) : undefined
    const inputReceipt = historyRow && raw.type === 'toolCall' ? raw[NATIVE_TOOL_INPUT] : live?.input
    if (inputReceipt) output[NATIVE_TOOL_INPUT] = inputReceipt
    const text = summary?.text ?? live?.text
    const toolOutput = (summary && successfulMethod === 'session.history.page' ? summary.output : live?.output)
    if (text !== undefined && (!summary || raw.toolName === undefined)) {
      if (summary) output.toolName = summary.toolName
      output[NATIVE_TOOL_SUMMARY] = text
      if (toolOutput && !historyRow) output[NATIVE_TOOL_OUTPUT] = toolOutput
    }
    const errorKind = errors.get(raw) ?? (successfulMethod === 'session.history.page' && history ? historyAssistantErrors.get(raw) : undefined)
    if (errorKind !== undefined) output[ASSISTANT_ERROR] = errorKind
    const summaryText = thinking.get(raw)
    if (summaryText) output[NATIVE_THINKING_SUMMARY] = {
      source: summaryText.source, text: summaryText.text, partial: summaryText.partial
    }
    return output
  }
  return { output: visit(value) }
}


const messageId = (value: Record<string, unknown>, scope: Record<string, unknown>) =>
  typeof value._pionLiveMessageId === 'string' && value._pionLiveMessageId.startsWith(`${scope.backendId}:`)
const validLiveScope = (value: unknown): value is Record<string, unknown> => objectRecord(value)
  && typeof value.backendId === 'string' && !!value.backendId && Number.isSafeInteger(value.revision) && (value.revision as number) >= 0
  && typeof value.cwd === 'string' && isAbsolute(value.cwd) && typeof value.sessionPath === 'string' && isAbsolute(value.sessionPath)

const stringField = (value: unknown) => typeof value === 'string' ? value : undefined
const numberField = (value: unknown) => typeof value === 'number' ? value : undefined
const booleanField = (value: unknown) => typeof value === 'boolean' ? value : undefined
const privateWidget = (raw: Record<string, unknown>) => Object.hasOwn(raw, 'widgetKey') || Object.hasOwn(raw, 'widgetLines')

function compactionEventDisplay(raw: Record<string, unknown>): Record<string, unknown> {
  const { type, reason } = raw
  return { type, _pionLive: raw._pionLive,
    reason: reason === 'manual' || reason === 'threshold' || reason === 'overflow' ? reason : undefined,
    aborted: booleanField(raw.aborted), willRetry: booleanField(raw.willRetry) }
}

function sessionListRow(raw: unknown): Record<string, unknown> {
  if (!objectRecord(raw)) return fail()
  return {
    path: stringField(raw.path), id: stringField(raw.id), projectCwd: stringField(raw.projectCwd),
    name: stringField(raw.name), preview: stringField(raw.preview), timestamp: stringField(raw.timestamp),
    mtime: numberField(raw.mtime), messageCount: numberField(raw.messageCount), totalTokens: numberField(raw.totalTokens),
    sidebarRevision: numberField(raw.sidebarRevision), optimistic: booleanField(raw.optimistic)
  }
}

function historySlotDisplay(raw: Record<string, unknown>): Record<string, unknown> {
  // History rows, the legacy entries adapter and forwarded append events can
  // carry physical SDK slots, including model-only summaries and replacement context.
  const { type, id, parentId, timestamp } = raw
  const boundary = type === 'compaction' || type === 'branch_summary'
  if (typeof id !== 'string' || !Object.hasOwn(raw, 'parentId') || typeof timestamp !== 'string') {
    return boundary ? { type: '_pion_omitted' } : raw
  }
  const slot = { type, id, parentId: parentId === null ? null : stringField(parentId), timestamp }
  if (boundary) return slot
  if (type === 'context_edit') return { ...slot, targetId: stringField(raw.targetId) }
  if (type === 'message' && objectRecord(raw.message)) {
    const message = raw.message
    if (privateWidget(message) || (message.role !== 'user' && message.role !== 'assistant' && message.role !== 'toolResult')) return slot
    if (Array.isArray(message.content)) {
      if (message.content.some(part => objectRecord(part) && privateWidget(part))) return slot
    }
  }
  return raw
}

function toolResultDisplay(raw: Record<string, unknown>): Record<string, unknown> {
  // Keep the compatibility body shell; only the separate receipt describes
  // output. Account for dropped array slots without traversing private values.
  return { role: raw.role === 'toolResult' ? raw.role : undefined,
    toolCallId: stringField(raw.toolCallId), toolName: stringField(raw.toolName), isError: booleanField(raw.isError), timestamp: numberField(raw.timestamp),
    _pionLiveMessageId: stringField(raw._pionLiveMessageId), _pionLiveEntryId: stringField(raw._pionLiveEntryId),
    _pionNativeEntryId: stringField(raw._pionNativeEntryId), _pionEntryInputId: stringField(raw._pionEntryInputId),
    _pionLiveTruncatedFields: raw._pionLiveTruncatedFields,
    content: raw.parentToolCallId != null || privateWidget(raw) ? undefined
      : typeof raw.content === 'string' || Array.isArray(raw.content) ? [] : undefined }
}

function toolExecutionDisplay(raw: Record<string, unknown>): Record<string, unknown> {
  const output = { type: raw.type, toolCallId: stringField(raw.toolCallId), toolName: stringField(raw.toolName),
    parentToolCallId: stringField(raw.parentToolCallId), _pionLive: raw._pionLive }
  const payload = (value: unknown) => objectRecord(value) && raw.parentToolCallId == null && !privateWidget(raw)
    ? toolResultDisplay(value) : undefined
  if (raw.type === 'tool_execution_end') return { ...output, isError: booleanField(raw.isError), result: payload(raw.result) }
  if (raw.type === 'tool_execution_update') return { ...output, partialResult: payload(raw.partialResult) }
  return output
}

function record(value: unknown, keys: string[]): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)
    || Object.keys(value).length !== keys.length || keys.some(key => !Object.hasOwn(value, key))) return fail()
  return value as Record<string, unknown>
}

/** The private service owns codec validation; this projection checks the wire shape. */
function validatePreviewResponse(value: unknown, method: PreviewMethod): void {
  const response = record(value, ['kind', 'id', 'ok', 'value'])
  if (response.kind !== 'response' || response.ok !== true || !Number.isSafeInteger(response.id)
    || (response.id as number) <= 0) return fail()
  const result = record(response.value, method === 'queue.preview' ? ['target', 'queue', 'imageIndex', 'thumbnail']
    : method === 'resources.preview' ? ['target', 'url', 'thumbnail'] : ['target', 'id', 'thumbnail'])
  const thumbnail = record(result.thumbnail, ['mimeType', 'width', 'height', 'data'])
  if (thumbnail.mimeType !== 'image/png' || !Number.isSafeInteger(thumbnail.width)
    || !Number.isSafeInteger(thumbnail.height) || (thumbnail.width as number) < 1
    || (thumbnail.height as number) < 1 || typeof thumbnail.data !== 'string'
    || !/^[A-Za-z0-9+/]*={0,2}$/.test(thumbnail.data)) return fail()
  if (method === 'generated.preview' && (typeof result.id !== 'string'
    || !/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(result.id))) return fail()
  const { target } = method === 'queue.preview' ? validateNativeQueuePreviewParams(result)
    : method === 'resources.preview' ? validateNativeRemoteResourceParams(result)
      : method === 'attachments.preview' ? validateNativeAttachmentPreviewParams(result)
        : { target: nativeConversationTarget(result.target) }
  if (!isAbsolute(target.cwd) || (target.sessionPath !== null && !isAbsolute(target.sessionPath))) return fail()
}

function imageSlot(mimeType: unknown): Record<string, unknown> {
  return { type: 'image', ...(typeof mimeType === 'string' ? { mimeType } : {}) }
}
