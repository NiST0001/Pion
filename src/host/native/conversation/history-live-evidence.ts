import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import { PION_MESSAGE_IDENTITY_TYPE, parseMessageIdentity, type MessageIdentity } from '../../../shared/message-identities'
import type { NativeHistoryTarget } from '../../../shared/desktop-protocol/native-history'
import { rememberDisplaySource } from '../../../main/agent/message-display-source'
import { privateToolDisplay } from './tool-summary'

/** Private runtime → Bridge handoff; neither field is part of the desktop wire. */
export const NATIVE_USER_APPEND_ENV = 'PION_NATIVE_USER_APPEND'
export const NATIVE_USER_APPEND_ENTRY = Symbol('nativeUserAppendEntry')

type MessageEntry = Extract<SessionEntry, { type: 'message' }>
type IdentityScope = Pick<MessageIdentity, 'cwd' | 'sessionId' | 'sessionPath' | 'runtimeId'>

// Match the history widget check even on SDK objects with inherited markers.
const privateAppendContent = (value: object) => 'widgetKey' in value || 'widgetLines' in value || privateToolDisplay(value)

function projectUserAppendMessage(value: unknown, inputId: string) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return
  const raw = value as Record<string, unknown>
  if (raw.role !== 'user' || typeof raw.timestamp !== 'number' || raw.redacted === true || privateAppendContent(raw)) return
  const { content } = raw
  const message = { role: 'user' as const, timestamp: raw.timestamp, _pionEntryInputId: inputId,
    ...(typeof raw._pionTurnInputId === 'string' ? { _pionTurnInputId: raw._pionTurnInputId } : {}) }
  if (typeof content === 'string') return { ...message, content }
  if (!Array.isArray(content)) return
  const parts: Array<{ type: 'text'; text: string } | { type: 'image'; mimeType: string; data: string }> = []
  for (const part of content) {
    // History hides private widget rows and omits redacted parts. Check the
    // original markers before either display projection reduces the shape.
    if (!part || typeof part !== 'object' || Array.isArray(part) || privateAppendContent(part)) return
    if (part.redacted === true) continue
    if (part.type === 'text' && typeof part.text === 'string') parts.push({ type: 'text', text: part.text })
    else if (part.type === 'image' && typeof part.mimeType === 'string') parts.push({ type: 'image', mimeType: part.mimeType, data: '' })
  }
  if (!content.length || parts.length) return { ...message, content: parts }
}

/** Call at the existing verified SDK append observer, with its captured scope
 * and the same object returned by SessionManager.getEntry(id). */
export function nativeUserAppendEvent(entry: MessageEntry, original: object, inputId: string, scope: IdentityScope) {
  if (entry.message !== original || entry.message.role !== 'user') return
  const receipt = parseMessageIdentity({ version: 1, ...scope, inputId, role: 'user', entryId: entry.id })
  if (!receipt || !receipt.inputId.startsWith(`${receipt.runtimeId}:message:`)) return
  const message = projectUserAppendMessage(entry.message, receipt.inputId)
  if (!message) return
  rememberDisplaySource(message, entry.message)
  return { type: 'message_end' as const, message, _pionSdkUserAppend: receipt }
}

type AppendOwner = Omit<IdentityScope, 'sessionId'> & { sessionId?: string }

export function nativeAppendIdentity(event: Record<string, unknown>, owner: AppendOwner, role: 'user' | 'assistant') {
  if (event.type !== 'message_end' || privateAppendContent(event)) return
  const receipt = parseMessageIdentity(role === 'user' ? event._pionSdkUserAppend : event._pionSdkAssistantAppend)
  if (!receipt || receipt.role !== role || !receipt.inputId.startsWith(`${receipt.runtimeId}:message:`)
    || receipt.cwd !== owner.cwd || receipt.sessionPath !== owner.sessionPath || receipt.runtimeId !== owner.runtimeId
    || (owner.sessionId !== undefined && receipt.sessionId !== owner.sessionId)) return
  const raw = event.message as Record<string, unknown> | undefined
  if (raw?.role === role && raw._pionEntryInputId === receipt.inputId) return receipt
}

/** Translate only the append observer's packet to a display row. SDK start/end
 * and send acceptance stay in their original accounting/ownership lanes. */
export function nativeUserAppendStart(event: Record<string, unknown>, owner: AppendOwner) {
  const receipt = nativeAppendIdentity(event, owner, 'user')
  if (!receipt) return
  const message = projectUserAppendMessage(event.message, receipt.inputId)
  if (!message) return
  return { type: 'message_start' as const, message, [NATIVE_USER_APPEND_ENTRY]: receipt.entryId }
}

export interface HistoryLiveEvidence {
  entryId: string
  /** Null is positive evidence that the SDK entry exists off the selected branch. */
  position: number | null
  inputId?: string
}

type OrderedSdkEvidence = { entryId: string; position: number | null; order: number }
type OrderedInputEvidence = { entryId: string; position: number; inputId: string; order: number }
export interface HistoryLiveIndex {
  readonly sdk: ReadonlyMap<string, OrderedSdkEvidence>
  readonly inputs: ReadonlyMap<string, OrderedInputEvidence>
  readonly pagePositions: ReadonlyMap<number, OrderedInputEvidence>
}

/** Scope and lineage are checked against the same snapshot as the page. */
export function* scanHistoryLiveEvidence(all: readonly FileEntry[], branch: readonly SessionEntry[],
  target: NativeHistoryTarget, positions: ReadonlyMap<string, number>): Generator<void, HistoryLiveIndex> {
  const sdk = new Map<string, OrderedSdkEvidence>()
  for (const entry of all) {
    yield
    if (entry.type === 'message' && !sdk.has(entry.id)) {
      sdk.set(entry.id, { entryId: entry.id, position: positions.get(entry.id) ?? null, order: sdk.size })
    }
  }
  // Validate both directions before keeping any correlation, including conflicts
  // outside the requested range. Repeated receipts for the same pair are harmless.
  const byInput = new Map<string, string | null>()
  const byEntry = new Map<string, string | null>()
  const claim = (map: Map<string, string | null>, from: string, to: string) => {
    map.set(from, map.has(from) && map.get(from) !== to ? null : to)
  }
  for (const [receiptPosition, entry] of branch.entries()) {
    yield
    if (entry.type !== 'custom' || entry.customType !== PION_MESSAGE_IDENTITY_TYPE) continue
    const data = parseMessageIdentity(entry.data)
    if (!data || data.cwd !== target.cwd || data.sessionPath !== target.sessionPath || data.sessionId !== target.sessionId
      || !data.inputId.startsWith(`${data.runtimeId}:message:`)) continue
    const position = positions.get(data.entryId)
    if (position === undefined || position >= receiptPosition) continue
    const message = branch[position]
    if (message?.type !== 'message' || message.message.role !== data.role) continue
    claim(byInput, data.inputId, data.entryId)
    claim(byEntry, data.entryId, data.inputId)
  }
  const inputs = new Map<string, OrderedInputEvidence>()
  const pagePositions = new Map<number, OrderedInputEvidence>()
  for (const [inputId, entryId] of byInput) {
    yield
    if (entryId === null || byEntry.get(entryId) !== inputId) continue
    const position = positions.get(entryId)!
    const match = { entryId, inputId, position, order: inputs.size }
    inputs.set(inputId, match)
    pagePositions.set(position, match)
  }
  return { sdk, inputs, pagePositions }
}

export function historyLiveEvidence(index: HistoryLiveIndex, start: number, end: number,
  probes: readonly string[]): HistoryLiveEvidence[] {
  const sdk: OrderedSdkEvidence[] = []
  const inputs = new Map<number, OrderedInputEvidence>()
  for (const probe of probes) {
    if (probe.startsWith('sdk:')) {
      const match = index.sdk.get(probe.slice(4))
      if (match) sdk.push(match)
    } else if (probe.startsWith('input:')) {
      const match = index.inputs.get(probe.slice(6))
      if (match) inputs.set(match.position, match)
    }
  }
  // Even empty probes opt into known correlations for this physical window.
  for (let position = start; position < end; position++) {
    const match = index.pagePositions.get(position)
    if (match) inputs.set(position, match)
  }
  // Preserve full-tree SDK order, then receipt order. Return fresh wire records.
  const evidence = new Map<string, HistoryLiveEvidence>()
  for (const { entryId, position } of sdk.sort((a, b) => a.order - b.order)) {
    evidence.set(entryId, { entryId, position })
  }
  for (const { entryId, position, inputId } of [...inputs.values()].sort((a, b) => a.order - b.order)) {
    evidence.set(entryId, { entryId, position, inputId })
  }
  return [...evidence.values()]
}
