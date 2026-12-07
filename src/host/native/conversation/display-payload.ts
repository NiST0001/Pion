import { isAbsolute } from 'node:path'
import { ASSISTANT_ERROR, historyAssistantErrors, LIVE_ASSISTANT_ERROR } from './assistant-error'
import { NATIVE_FILE_CHANGE } from '../../../shared/desktop-protocol/native-file-change'
import { NATIVE_GIT_CONFLICT_JSON_BYTES } from '../../../shared/desktop-protocol/native-p4-git'
import { NATIVE_TOOL_OUTPUT, NATIVE_TOOL_SUMMARY } from '../../../shared/desktop-protocol/native-tool-summary'
import { IPC_EVENTS } from '../../../shared/ipc'
import { NATIVE_THINKING_SUMMARY, type NativeThinkingSummary } from '../../../shared/desktop-protocol/native-thinking-summary'
import { snapshotThinkingSummary } from '../../../shared/responses-display-summary'
import { historyToolSummaries, liveToolSummary } from './tool-summary'
import { FILE_CHANGE_WIRE_BYTES, fileChangeForToolResult, isFileChangeHistoryPage } from './history-file-changes'
import { historyImages } from './history-user-images'
import { encodedHistoryPages } from './history-transfer'
import type { historyToolSummary } from './tool-summary'
import type { WireEntry } from '../../../shared/types'
import { NATIVE_TOOL_IMAGES } from '../../../shared/desktop-protocol/native-tool-images'
import { NATIVE_USER_IMAGES } from '../../../shared/desktop-protocol/native-user-images'
import { parseNativeConversationParams } from '../../../shared/desktop-protocol/native-conversation'
import { parseNativeRemoteResourceParams } from '../../../shared/desktop-protocol/native-remote-resources'
import { NATIVE_ATTACHMENT_PREVIEW_LIMITS, parseNativeAttachmentPreviewParams } from '../../../shared/desktop-protocol/native-attachment-preview'

/** G1 display projection only: SDK/RunStore originals and their identities remain
 * untouched. Text clipping is explicit and local to the object owning the field.
 * Native consumers must propagate the receipt through content parts/snapshots;
 * a clipped final is display-only, while an actual empty final stays authoritative.
 */
export const NATIVE_DISPLAY_TEXT_BYTES = 96 * 1024
export const NATIVE_DISPLAY_FIELD_BYTES = 64 * 1024
export const NATIVE_DISPLAY_METADATA_BYTES = 192 * 1024
export const NATIVE_DISPLAY_TRUNCATION = '_pionDisplayTruncation'
export const NATIVE_QUEUE_DISPLAY_TRUNCATION = '_pionQueueDisplayTruncation'
const QUEUE_SUMMARY_POINTS = 160 // Match the Rust queue summary before the ellipsis.
const ELLIPSIS = '…'
const ELLIPSIS_BYTES = Buffer.byteLength(ELLIPSIS, 'utf8')
export const NATIVE_DISPLAY_NODES = 16000
const MAX_NODES = NATIVE_DISPLAY_NODES

// UTF-8 bytes expanded at most sixfold by JSON quoting (including lone UTF-16
// surrogates). Metadata includes all keys, containers, scalars and receipts.
// Ordinary serialized output <= 192 KiB + 6 * 96 KiB = 768 KiB. A trusted
// preview response adds <=128 KiB canonical ASCII base64: total <=896 KiB.
// Reader-owned history meters actual wire bytes instead. The fallback still
// budgets verified file and media receipts separately.
const displayFields = new Set(['content', 'text', 'body', 'delta', 'errorMessage', 'snapshotMessage'])
const privateReasoningTypes = /^(?:thinking(?:_(?:start|delta|end))?|redacted_thinking|analysis|reasoning(?:_text)?|summary_text|response\.reasoning(?:_.*)?)$/
const privateReasoningKeys = new Set(['thinking', 'thinkingSignature', 'textSignature', 'signature', 'analysis', 'reasoning', 'reasoning_content', 'encrypted_content', 'redacted_thinking'])
const fail = (): never => { throw new Error('Native display payload budget exceeded') }

function prefix(value: string, limit: number, points = Infinity): string {
  if (points === Infinity && (value.length * 3 <= limit || value.length <= limit && Buffer.byteLength(value, 'utf8') <= limit)) return value
  let bytes = 0, end = 0
  for (const point of value) {
    if (points-- === 0) break
    const size = Buffer.byteLength(point, 'utf8')
    if (bytes + size > limit) break
    bytes += size; end += point.length
  }
  return value.slice(0, end)
}

/** The second argument comes only from the actual successful request dispatch,
 * never from an event, response value, or any flag carried by the payload. */
export type NativeDisplaySuccessMethod = 'attachments.preview' | 'generated.preview' | 'resources.preview' | 'session.history.page' | 'session.state' | 'session.list' | 'business.git.readConflict'
export function nativeDisplayPayload(value: unknown, successfulMethod?: NativeDisplaySuccessMethod, includeHistoryImages = true): unknown {
  if (successfulMethod === 'session.history.page' && objectRecord(value) && value.kind === 'response'
    && value.ok === true && objectRecord(value.value)) {
    const encoded = encodedHistoryPages.get(value.value)
    if (encoded) {
      const json = includeHistoryImages && historyImages(value.value) && encoded.withImages || encoded.plain
      return { ...value, value: JSON.parse(json) }
    }
  }
  return projectDisplay(value, successfulMethod, includeHistoryImages).output
}

/** Reader-only projection over its whitelisted SDK slot and private receipts. */
export function projectHistoryRow(row: WireEntry, summary?: HistoryRowSummary) {
  return projectDisplay(row, 'session.history.page', false, { row, summary })
}

type HistoryRowSummary = NonNullable<ReturnType<typeof historyToolSummary>>
function projectDisplay(value: unknown, successfulMethod?: NativeDisplaySuccessMethod, includeHistoryImages = true,
  historyRow?: { row: WireEntry; summary?: HistoryRowSummary }) {
  if (objectRecord(value) && (successfulMethod === 'session.list' && value.kind === 'response' && value.ok === true
    || value.kind === 'event' && value.channel === IPC_EVENTS.AgentSessions) && Array.isArray(value.value)) {
    value = { ...value, value: value.value.map(sessionListRow) }
  }
  const preview = successfulMethod === 'attachments.preview' || successfulMethod === 'generated.preview'
    || successfulMethod === 'resources.preview' ? successfulMethod : undefined
  if (preview) validatePreviewResponse(value, preview)
  const page = !preview && objectRecord(value) && value.kind === 'response' && value.ok === true
    && objectRecord(value.value) ? value.value : undefined
  const conflictPayload = successfulMethod === 'business.git.readConflict' && page?.domain === 'git'
    && page.operation === 'readConflict' && objectRecord(page.payload) ? page.payload : undefined
  const history = historyRow || page && isFileChangeHistoryPage(page)
  const summaries = page && history ? historyToolSummaries(page) : undefined
  const liveEvent = objectRecord(value) && value.kind === 'event' && value.channel === IPC_EVENTS.AgentEvent
    && objectRecord(value.value) ? value.value : undefined
  const images = includeHistoryImages && successfulMethod === 'session.history.page' && page ? historyImages(page) : undefined
  const thinking = new Map<object, NativeThinkingSummary>()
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
  if (historyRow) addThinking(historyRow.row.message, message => snapshotThinkingSummary(message.content))
  if (successfulMethod === 'session.history.page' && page && history && objectRecord(page.page) && Array.isArray(page.page.entries)) {
    for (const entry of page.page.entries) if (objectRecord(entry) && entry.type === 'message') {
      addThinking(entry.message, message => snapshotThinkingSummary(message.content))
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
      }
      addLiveError(event, scope)
    }
  }
  if (liveEvent?.type === 'message_end' && liveEvent.parentToolCallId == null && validLiveScope(liveEvent._pionLive)) {
    const scope = liveEvent._pionLive
    addThinking(liveEvent.message, message => messageId(message, scope) ? snapshotThinkingSummary(message.content) : undefined)
    addLiveError(liveEvent, liveEvent._pionLive)
  }
  let nodes = 0, metadata = 0, changeBytes = 0, textRemaining = NATIVE_DISPLAY_TEXT_BYTES
  // GPUI also bounds the concatenation of one row's text parts. This local
  // cap never consumes another row's allowance and uses the same field receipt.
  let historyTextRemaining = 256 * 1024
  let toolPreviewRemaining = 12 * 1024 // Inside, not in addition to, the metadata budget.
  const optionalSummaries: Array<() => void> = []
  const optionalToolPreviews: Array<() => void> = []
  const charge = (bytes: number) => {
    metadata += bytes
    if (metadata > NATIVE_DISPLAY_METADATA_BYTES) fail()
  }
  const keyCharge = (key: string) => charge(6 * Buffer.byteLength(key, 'utf8') + 4)
  const chargeNodes = (count: number) => { if ((nodes += count) > MAX_NODES) fail() }
  const visit = (input: unknown, depth: number, display = false, previewPath = -1,
    queueSnapshot = false, onQueueClip?: () => void, messageContent = false): unknown => {
    chargeNodes(1)
    if (depth > 64) return fail()
    if (typeof input === 'string') {
      if (previewPath === 3) {
        // Exactly response.value.thumbnail.data, already validated below. ASCII
        // base64 needs no JSON escaping; its quotes remain ordinary metadata.
        charge(2)
      } else if (display) {
        charge(2)
        const size = Buffer.byteLength(input, 'utf8')
        if (historyRow) historyTextRemaining -= size
        else textRemaining -= size
      } else charge(6 * Buffer.byteLength(input, 'utf8') + 2)
      return input
    }
    if (input === null) { charge(4); return null }
    if (typeof input === 'boolean') { charge(5); return input }
    if (typeof input === 'number' && Number.isFinite(input)) { charge(32); return input }
    if (typeof input !== 'object') return fail()
    if (Array.isArray(input)) {
      charge(2 + input.length)
      // Array lengths and tiny values share the structural/metadata budget;
      // no truncation of membership or identity is permitted.
      // JSON arrays retain absent/undefined members as null; object optionals
      // remain omitted below. Preserve the exact indices and cardinality.
      return Array.from(input, item => {
        if (onQueueClip && typeof item === 'string') {
          let summary = prefix(item, textRemaining, QUEUE_SUMMARY_POINTS)
          if (summary !== item) {
            onQueueClip()
            // An empty string plus the queue receipt retains the row when even
            // the ellipsis does not fit.
            summary = textRemaining >= ELLIPSIS_BYTES
              ? prefix(summary, textRemaining - ELLIPSIS_BYTES) + ELLIPSIS : ''
          }
          return visit(summary, depth + 1, true)
        }
        if (messageContent && (!objectRecord(item) || item.redacted === true
          || (item.type !== 'text' && item.type !== 'image' && item.type !== 'toolCall'))) {
          return visit({ type: '_pion_omitted' }, depth + 1)
        }
        return visit(item === undefined ? null : item, depth + 1)
      })
    }
    const raw = input as Record<string, unknown>
    const contextSummary = raw === historyRow?.row && (raw.type === 'compaction' || raw.type === 'branch_summary')
    if (raw === conflictPayload) {
      // Git supplies a flat, bounded projection. Charge its actual serialized
      // size separately from chat metadata's worst-case string expansion.
      if (Buffer.byteLength(JSON.stringify(raw), 'utf8') > NATIVE_GIT_CONFLICT_JSON_BYTES) return fail()
      return raw
    }
    // Receipts are minted by this projection only, even on redacted images.
    if (Object.hasOwn(raw, NATIVE_DISPLAY_TRUNCATION) || Object.hasOwn(raw, NATIVE_QUEUE_DISPLAY_TRUNCATION)) return fail()
    // Drop the whole opaque image payload, including nested/unknown properties.
    // MIME is metadata and follows the same fail-closed budget as identities.
    const object = raw.type === 'compaction_start' || raw.type === 'compaction_end' ? compactionEventDisplay(raw)
      : typeof raw.type === 'string' && privateReasoningTypes.test(raw.type) ? { type: '_pion_omitted' }
      : raw.type === 'image' ? imageSlot(raw.mimeType)
      : raw.type === 'toolCall' ? { type: 'toolCall', id: stringField(raw.id), name: stringField(raw.name) }
        : raw.role === 'toolResult' ? toolResultDisplay(raw, chargeNodes)
          : raw.type === 'tool_execution_start' || raw.type === 'tool_execution_end' || raw.type === 'tool_execution_update'
            ? toolExecutionDisplay(raw, chargeNodes)
            : raw.type === 'toolcall_start' || raw.type === 'toolcall_delta' || raw.type === 'toolcall_end'
              ? { type: raw.type, contentIndex: numberField(raw.contentIndex), partial: raw.partial }
              : historySlotDisplay(raw, raw === historyRow?.row)
    charge(2)
    const output: Record<string, unknown> = {}
    const fields: string[] = []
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
        || key === NATIVE_TOOL_IMAGES || key === NATIVE_THINKING_SUMMARY
        || (message || raw.type === 'text') && privateReasoningKeys.has(key)
        || key === '_pionTurnInputId' && (raw.role === 'user' || raw.role === 'assistant')) continue
      keyCharge(key)
      let projected = item
      // Only the reader's approved boundary summary uses the normal text
      // quota and field receipt. Legacy entries and replay carry shells only.
      const isText = typeof item === 'string' && (displayFields.has(key) || contextSummary && key === 'summary')
      if (isText) {
        projected = prefix(item, Math.min(NATIVE_DISPLAY_FIELD_BYTES, historyRow ? historyTextRemaining : textRemaining))
        if (projected !== item) fields.push(key)
      }
      const nextPath = (previewPath === 0 && key === 'value') ? 1
        : (previewPath === 1 && key === 'thumbnail') ? 2
          : (previewPath === 2 && key === 'data') ? 3 : -1
      let queueClipped = false
      const queueClip = isQueue && (key === 'steering' || key === 'followUp') ? () => { queueClipped = true } : undefined
      Object.defineProperty(output, key, {
        value: visit(projected, depth + 1, isText, nextPath, key === 'queuedMessages', queueClip, message && key === 'content'), enumerable: true
      })
      if (queueClipped) queueFields.push(key)
    }
    const addReceipt = (key: string, fields: string[]) => {
      if (!fields.length) return
      keyCharge(key)
      const receipt = { version: 1, displayOnly: true, truncated: true, fields }
      Object.defineProperty(output, key, { value: visit(receipt, depth + 1), enumerable: true })
    }
    addReceipt(NATIVE_DISPLAY_TRUNCATION, fields)
    // Rust's existing Live/History receipt accepts scalar display fields only.
    addReceipt(NATIVE_QUEUE_DISPLAY_TRUNCATION, queueFields)
    const change = !historyRow && history && raw.role === 'toolResult' && raw.isError === false && fileChangeForToolResult(raw)
    if (change) {
      // Already canonical and line-budgeted; generic text clipping would make
      // omittedLines inaccurate. Charge the exact encoded fragment instead.
      changeBytes += Buffer.byteLength(JSON.stringify(change), 'utf8') + NATIVE_FILE_CHANGE.length + 4
      if (changeBytes > FILE_CHANGE_WIRE_BYTES) return fail()
      output[NATIVE_FILE_CHANGE] = change
    }
    const summary = raw.role === 'toolResult' ? raw === historyRow?.row.message ? historyRow.summary : summaries?.get(raw) : undefined
    const live = raw === liveEvent && raw.type === 'tool_execution_end' ? liveToolSummary(raw) : undefined
    const text = summary?.text ?? live?.text
    const toolOutput = (summary && successfulMethod === 'session.history.page' ? summary.output : live?.output)
    if (text !== undefined && (!summary || raw.toolName === undefined)) {
      // Charge actual JSON bytes (canonical keys and generated strings).
      // Add only after all required structure has been charged.
      optionalSummaries.push(() => {
        const fields = { ...(summary ? { toolName: summary.toolName } : {}), [NATIVE_TOOL_SUMMARY]: text }
        const bytes = Buffer.byteLength(JSON.stringify(fields), 'utf8')
        const count = summary ? 2 : 1
        if (metadata + bytes > NATIVE_DISPLAY_METADATA_BYTES || nodes + count > MAX_NODES) return
        charge(bytes)
        chargeNodes(count)
        Object.assign(output, fields)
        if (toolOutput && !historyRow) optionalToolPreviews.push(() => {
          const bytes = Buffer.byteLength(JSON.stringify({ [NATIVE_TOOL_OUTPUT]: toolOutput }), 'utf8')
          if (bytes > toolPreviewRemaining || metadata + bytes > NATIVE_DISPLAY_METADATA_BYTES || nodes + 4 > MAX_NODES) return
          toolPreviewRemaining -= bytes
          charge(bytes); chargeNodes(4)
          output[NATIVE_TOOL_OUTPUT] = toolOutput
        })
      })
    }
    const errorKind = errors.get(raw) ?? (successfulMethod === 'session.history.page' && history ? historyAssistantErrors.get(raw) : undefined)
    if (errorKind !== undefined) optionalSummaries.push(() => {
      const bytes = JSON.stringify({ [ASSISTANT_ERROR]: errorKind }).length + 1
      if (metadata + bytes > NATIVE_DISPLAY_METADATA_BYTES || nodes + 1 > MAX_NODES) return
      charge(bytes); chargeNodes(1)
      output[ASSISTANT_ERROR] = errorKind
    })
    const reasoningSummary = thinking.get(raw)
    if (reasoningSummary) optionalSummaries.push(() => {
      // Charge the receipt structure and text independently, after ordinary
      // answer text. If even the receipt cannot fit, omit the optional field.
      const overhead = NATIVE_THINKING_SUMMARY.length + reasoningSummary.source.length + 48
      if (metadata + overhead > NATIVE_DISPLAY_METADATA_BYTES || nodes + 4 > MAX_NODES) return
      const text = historyRow ? reasoningSummary.text : prefix(reasoningSummary.text, textRemaining)
      charge(overhead); chargeNodes(4); if (!historyRow) textRemaining -= Buffer.byteLength(text, 'utf8')
      output[NATIVE_THINKING_SUMMARY] = { source: reasoningSummary.source, text, partial: reasoningSummary.partial || text !== reasoningSummary.text }
    })
    const toolImages = raw.role === 'toolResult' && images?.tools.get(raw)
    if (toolImages) output[NATIVE_TOOL_IMAGES] = toolImages
    const userImages = images?.rows.get(raw)
    if (userImages) {
      // Only the exact verified page slot can acquire this budgeted, bytes-only
      // display receipt. Events and ordinary responses always strip the field.
      const message = output.message ?? userImages.shell
      if (objectRecord(message) && message.role === 'user') {
        return { ...output, message: { ...message, [NATIVE_USER_IMAGES]: userImages.receipt } }
      }
    }
    return output
  }
  const output = visit(value, 0, false, preview ? 0 : -1)
  for (const add of optionalSummaries) add()
  // Favor the newest results on a window with more eligible previews than room.
  for (const add of optionalToolPreviews.reverse()) add()
  return { output, nodes, metadata }
}

const objectRecord = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)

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

function historySlotDisplay(raw: Record<string, unknown>, verifiedRow: boolean): Record<string, unknown> {
  // The legacy entries adapter and forwarded append events can carry physical
  // SDK slots, including model-only summaries and replacement context.
  const { type, id, parentId, timestamp } = raw
  const boundary = type === 'compaction' || type === 'branch_summary'
  if (typeof id !== 'string' || !Object.hasOwn(raw, 'parentId') || typeof timestamp !== 'string') {
    return boundary ? { type: '_pion_omitted' } : raw
  }
  const slot = { type, id, parentId: parentId === null ? null : stringField(parentId), timestamp }
  if (boundary) {
    if (!verifiedRow || typeof raw.summary !== 'string') return slot
    return type === 'branch_summary' ? { ...slot, summary: raw.summary }
      : { ...slot, summary: raw.summary, firstKeptEntryId: stringField(raw.firstKeptEntryId), tokensBefore: numberField(raw.tokensBefore) }
  }
  if (type === 'context_edit') return { ...slot, targetId: stringField(raw.targetId) }
  if (type === 'message' && objectRecord(raw.message)) {
    const message = raw.message
    if (privateWidget(message) || (message.role !== 'user' && message.role !== 'assistant' && message.role !== 'toolResult')) return slot
    if (Array.isArray(message.content)) {
      if (message.content.length > MAX_NODES) return fail()
      if (message.content.some(part => objectRecord(part) && privateWidget(part))) return slot
    }
  }
  return raw
}

function toolResultDisplay(raw: Record<string, unknown>, chargeNodes: (count: number) => void): Record<string, unknown> {
  // Keep the compatibility body shell; only the separate receipt describes
  // output. Account for dropped array slots without traversing private values.
  if (Array.isArray(raw.content)) chargeNodes(raw.content.length)
  return { role: raw.role === 'toolResult' ? raw.role : undefined,
    toolCallId: stringField(raw.toolCallId), toolName: stringField(raw.toolName), isError: booleanField(raw.isError), timestamp: numberField(raw.timestamp),
    _pionLiveMessageId: stringField(raw._pionLiveMessageId), _pionLiveEntryId: stringField(raw._pionLiveEntryId),
    _pionNativeEntryId: stringField(raw._pionNativeEntryId), _pionEntryInputId: stringField(raw._pionEntryInputId),
    _pionLiveTruncatedFields: raw._pionLiveTruncatedFields,
    content: raw.parentToolCallId != null || privateWidget(raw) ? undefined
      : typeof raw.content === 'string' || Array.isArray(raw.content) ? [] : undefined }
}

function toolExecutionDisplay(raw: Record<string, unknown>, chargeNodes: (count: number) => void): Record<string, unknown> {
  const output = { type: raw.type, toolCallId: stringField(raw.toolCallId), toolName: stringField(raw.toolName),
    parentToolCallId: stringField(raw.parentToolCallId), _pionLive: raw._pionLive }
  const payload = (value: unknown) => objectRecord(value) && raw.parentToolCallId == null && !privateWidget(raw)
    ? toolResultDisplay(value, chargeNodes) : undefined
  if (raw.type === 'tool_execution_end') return { ...output, isError: booleanField(raw.isError), result: payload(raw.result) }
  if (raw.type === 'tool_execution_update') return { ...output, partialResult: payload(raw.partialResult) }
  return output
}

function record(value: unknown, keys: string[]): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)
    || Object.keys(value).length !== keys.length || keys.some(key => !Object.hasOwn(value, key))) return fail()
  return value as Record<string, unknown>
}

/** Service already validates the derived PNG codec output. Recheck the complete
 * wire shape, canonical bytes, PNG chunk boundaries and declared dimensions here;
 * no decoding, resampling, quality fallback or original-image forwarding. */
function validatePreviewResponse(value: unknown, method: 'attachments.preview' | 'generated.preview' | 'resources.preview'): void {
  const response = record(value, ['kind', 'id', 'ok', 'value'])
  if (response.kind !== 'response' || response.ok !== true || !Number.isSafeInteger(response.id)
    || (response.id as number) <= 0) return fail()
  const result = record(response.value, method === 'resources.preview' ? ['target', 'url', 'thumbnail'] : ['target', 'id', 'thumbnail'])
  const thumbnail = record(result.thumbnail, ['mimeType', 'width', 'height', 'data'])
  const { dimension, bytes: maxBytes } = NATIVE_ATTACHMENT_PREVIEW_LIMITS
  if (thumbnail.mimeType !== 'image/png' || !Number.isSafeInteger(thumbnail.width)
    || !Number.isSafeInteger(thumbnail.height) || (thumbnail.width as number) < 1
    || (thumbnail.height as number) < 1 || (thumbnail.width as number) > dimension
    || (thumbnail.height as number) > dimension || typeof thumbnail.data !== 'string'
    || thumbnail.data.length > 4 * Math.ceil(maxBytes / 3)
    || !/^[A-Za-z0-9+/]*={0,2}$/.test(thumbnail.data)) return fail()
  const bytes = Buffer.from(thumbnail.data, 'base64')
  if (bytes.length > maxBytes || bytes.length < 57 || bytes.toString('base64') !== thumbnail.data
    || !bytes.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))) return fail()
  let offset = 8, hasData = false, ended = false
  while (offset + 12 <= bytes.length) {
    const length = bytes.readUInt32BE(offset)
    const type = bytes.toString('latin1', offset + 4, offset + 8)
    if (length > bytes.length - offset - 12) return fail()
    if (offset === 8) {
      if (type !== 'IHDR' || length !== 13 || bytes.readUInt32BE(offset + 8) !== thumbnail.width
        || bytes.readUInt32BE(offset + 12) !== thumbnail.height
        || bytes[offset + 16] !== 8 || bytes[offset + 17] !== 6
        || bytes[offset + 18] !== 0 || bytes[offset + 19] !== 0 || bytes[offset + 20] !== 0) return fail()
    } else if (type === 'IDAT') {
      if (!length) return fail()
      hasData = true
    } else if (type === 'IEND') {
      if (length || !hasData || offset + 12 !== bytes.length) return fail()
      ended = true
    } else return fail()
    offset += length + 12
  }
  if (!ended || offset !== bytes.length) return fail()
  if (method === 'generated.preview' && (typeof result.id !== 'string'
    || !/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(result.id))) return fail()
  const { target } = method === 'resources.preview'
    ? parseNativeRemoteResourceParams(JSON.stringify({ target: result.target, url: result.url }))
    : method === 'attachments.preview'
      ? parseNativeAttachmentPreviewParams(JSON.stringify({ target: result.target, id: result.id }))
      : parseNativeConversationParams('conversation.select', JSON.stringify({ target: result.target }))
  if (!isAbsolute(target.cwd) || (target.sessionPath !== null && !isAbsolute(target.sessionPath))) return fail()
}

function imageSlot(mimeType: unknown): Record<string, unknown> {
  return { type: 'image', ...(typeof mimeType === 'string' ? { mimeType } : {}) }
}
