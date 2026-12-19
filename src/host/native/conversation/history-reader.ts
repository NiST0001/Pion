import { objectRecord as record } from './object-record'
import { createHash, randomUUID } from 'node:crypto'
import { constants, type BigIntStats } from 'node:fs'
import { lstat, open, realpath, type FileHandle } from 'node:fs/promises'
import { basename, dirname, isAbsolute, join, parse, resolve, sep } from 'node:path'
import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import { sessionDiscoveryDirectory } from '../../../main/agent/session-discovery'
import { branchTasks } from '../../../main/agent/wire'
import type { NativeP4PersistedTaskDisplay } from '../../../shared/desktop-protocol/native-p4-tasks'
import type { TurnTiming } from '../../../shared/conversation-timing'
import { isImageGenerationHistory } from '../../../shared/image-generation'
import { validateNativeHistoryParams } from '../../../shared/desktop-protocol/native-history'
import { NATIVE_TOOL_INPUT } from '../../../shared/desktop-protocol/native-tool-summary'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { historyLiveEvidence, scanHistoryLiveEvidence, type HistoryLiveIndex } from './history-live-evidence'
import { HistoryPublication, historyPublications, scanHistoryFingerprints, scanHistoryPrefix, scopedHistoryGuards } from './history-transfer'
import { encodeHistoryRow, historyFrameBudget, registerEncodedHistoryIndex, registerEncodedHistoryPage, type EncodedHistoryRow } from './history-encoding'
import { scanHistoryBranch, type HistoryAncestry } from './history-branch'
import { batchHistory, historyCheckpoint, type HistoryCheckpoint } from './history-work'
import { assistantErrorKind, historyAssistantErrors } from './assistant-error'
import { historyImageField, historyUserDraft, type HistoryJpegEncoder } from './history-user-images'
import type { HistoryAssistantImagePrivacy } from './history-tool-images'
import { captureHistoryFileChange, markFileChangeHistoryPage, scanHistoryTools, type HistoryToolLink } from './history-file-changes'
import { historyToolInput, historyToolSummary, privateToolDisplay } from './tool-summary'
import type {
  NativeHistoryIndexParams, NativeHistoryIndexResponse, NativeHistoryPageParams,
  NativeHistoryPageResponse, NativeHistoryResponses, NativeHistoryTarget
} from '../../../shared/desktop-protocol/native-history'
import type { HistoryLandmark, WireContentPart, WireEntry, WireMessage } from '../../../shared/types'
import { captureSnapshotThinkingSummary } from '../../../shared/responses-display-summary'
import { assistantCostUsage } from './display-payload'

export type { NativeHistoryPageParams, NativeHistoryPageResponse, NativeHistoryIndexParams, NativeHistoryIndexResponse }

export { NATIVE_HISTORY_RESPONSE_BYTES } from './history-encoding'
export class NativeHistoryReadError extends Error {
  constructor(readonly closeUnknown = false) { super('Native history unavailable') }
}
const fail = (): never => { throw new NativeHistoryReadError() }
// An ordinary append invalidates this attempt, not the connection's reader.
class HistorySourceChanged extends NativeHistoryReadError {}
const text = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && !v.includes('\0')
const clock = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v) && Number.isFinite(new Date(v).getTime())
// New sessions change directory timestamps. Only source bytes need a full stamp.
const sourceStamp = (s: BigIntStats): string => s.isDirectory()
  ? `${s.dev}:${s.ino}:${s.mode}` : [s.dev, s.ino, s.mode, s.size, s.mtimeNs, s.ctimeNs].join(':')
// Darwin <fcntl.h>: reject symlinks in every component, including the leaf.
const DARWIN_NOFOLLOW_ANY = 0x20000000

function verifiedEntries(bytes: Buffer, target: NativeHistoryTarget,
  parse: typeof import('@earendil-works/pi-coding-agent').parseSessionEntries): FileEntry[] {
  const raw = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes)
  const entries: Record<string, unknown>[] = []
  const ids = new Set<string>()
  const parsed = parse(raw)
  let lineCount = 0
  let offset = 0
  while (offset < raw.length) {
    const newline = raw.indexOf('\n', offset)
    const end = newline < 0 ? raw.length : newline
    const line = raw.slice(offset, end)
    offset = end + 1
    if (!line.trim()) continue
    lineCount++
  }
  // The public SDK parser uses normal JSON.parse and skips malformed lines.
  // Keep true JSON failures explicit without a second parser or intake budget.
  if (parsed.length !== lineCount) return fail()
  for (const entry of parsed) {
    if (!record(entry) || !text(entry.type)) return fail()
    if (!entries.length) {
      // v2 already stores stable tree IDs. The SDK's v2→v3 migration only
      // changes the header and hookMessage role, and inMemory keeps it read-only.
      // v1 allocates fresh IDs on each SDK load, so it has no persisted anchors.
      if (entry.type !== 'session' || (entry.version !== 2 && entry.version !== 3) || entry.cwd !== target.cwd || !text(entry.id) || entry.id !== target.sessionId
        || !text(entry.timestamp) || !Number.isFinite(Date.parse(entry.timestamp))) return fail()
    } else {
      if (entry.type === 'session' || !text(entry.id) || ids.has(entry.id)
        || !(entry.parentId === null || (text(entry.parentId) && ids.has(entry.parentId)))
        || !text(entry.timestamp) || !Number.isFinite(Date.parse(entry.timestamp))) return fail()
      // Parents must already exist in append-only v2/v3. This also excludes cycles,
      // self references and forward/orphan references before SDK traversal.
      ids.add(entry.id)
      if (entry.type === 'message' && (!record(entry.message) || !text(entry.message.role))) return fail()
    }
    entries.push(entry)
  }
  if (!entries.length) return fail()
  return entries as unknown as FileEntry[]
}

const historySlot = ({ type, id, parentId, timestamp }: SessionEntry): WireEntry => ({ type, id, parentId, timestamp })
const widget = (payload: object) => 'widgetKey' in payload || 'widgetLines' in payload
const redacted = (payload: object) => 'redacted' in payload && payload.redacted === true

function visible(entry: SessionEntry, timing?: TurnTiming | null, displaySummary = false, context = false): WireEntry {
  // Every physical branch slot survives projection. Compaction and branch
  // summaries remain typed boundaries, with their bodies kept in the SDK.
  const slot = historySlot(entry)
  if (entry.type !== 'message') return slot
  const original = entry.message
  if (widget(original) || redacted(original)
    || (context && original.role === 'toolResult' && (privateToolDisplay(original) || privateToolDisplay(original.details)))) return slot
  const message = original
  if (message.role !== 'user' && message.role !== 'assistant' && message.role !== 'toolResult') return slot
  if (message.role === 'toolResult' && !text(message.toolCallId)) return slot
  const parts: WireContentPart[] = []
  // Tool bodies stay local. The file card and summary have independent receipts.
  const showText = message.role !== 'toolResult'
  if (typeof message.content === 'string') {
    if (showText) parts.push({ type: 'text', text: message.content })
  }
  else if (Array.isArray(message.content)) {
    for (const part of message.content) {
      if (!record(part) || !text(part.type)) return fail()
      if (widget(part)) return slot
      if (context && original.role === 'toolResult' && (redacted(part) || privateToolDisplay(part))) return slot
      if (redacted(part)) continue
      if (part.type === 'text') {
        if (typeof part.text !== 'string') return fail()
        if (showText) {
          parts.push({ type: 'text', text: part.text })
        }
      } else if (message.role === 'assistant' && part.type === 'toolCall') {
        if (!text(part.id) || !text(part.name) || (context && (privateToolDisplay(original) || privateToolDisplay(part)))) continue
        const input = historyToolInput(original, part)
        parts.push({ type: 'toolCall', id: part.id, name: part.name, ...(input && { [NATIVE_TOOL_INPUT]: input }) })
      }
    }
  } else return fail()
  const timestamp: unknown = message.timestamp
  if (timestamp !== undefined && !clock(timestamp)) return fail()
  const summary = displaySummary && captureSnapshotThinkingSummary(message, parts)
  // Preserve the physical assistant message if an explicit summary is its only
  // visible field. Ambiguous thinking-only entries remain unsupported slots.
  const failed = displaySummary && message.role === 'assistant' && message.stopReason === 'error'
    && (!('parentToolCallId' in message) || message.parentToolCallId == null)
  const usage = assistantCostUsage(message)
  if (!usage && !failed && !(summary && (summary.text || summary.partial)) && !parts.length
    && message.content.length !== 0 && message.role !== 'toolResult') return slot
  const projected: WireMessage = { role: message.role, content: parts, ...(usage ? { usage } : {}), ...(timestamp === undefined ? {} : { timestamp }),
    ...(message.role === 'user' && timing !== undefined ? { _pionTurnTiming: timing } : {}),
    ...(message.role === 'toolResult' ? { toolCallId: message.toolCallId,
      ...(typeof message.isError === 'boolean' ? { isError: message.isError } : {}) } : {}) }
  if (message.role === 'assistant' && message.stopReason !== undefined) {
    if (!['pending', 'stop', 'length', 'toolUse', 'error', 'aborted', 'deferred'].includes(message.stopReason)) return fail()
    projected.stopReason = message.stopReason
    if (failed) historyAssistantErrors.set(projected, assistantErrorKind(message))
  }
  return { ...slot, message: projected }
}
function userSnippet(message: { content: unknown }): string {
  // Same user-text privacy as visible(), without projecting rows, media or
  // tool payloads. A late widget part hides the whole message.
  if (widget(message) || redacted(message)) return ''
  let snippet = '', hasText = false, full = false
  const append = (value: string) => {
    if (full || snippet.length === 160) return
    if (hasText) snippet += '\n'
    hasText = true
    for (const point of value) {
      if (snippet.length + point.length > 160) { full = true; break }
      snippet += point === '\0' ? '\uFFFD' : point
    }
  }
  const content = message.content
  if (typeof content === 'string') append(content)
  else if (Array.isArray(content)) {
    for (const part of content) {
      if (!record(part) || !text(part.type)) return fail()
      if (widget(part)) return ''
      if (redacted(part) || part.type !== 'text') continue
      const value = part.text
      if (typeof value !== 'string') return fail()
      append(value)
    }
  } else return fail()
  return snippet
}
interface HistoryPath { path: string; handle?: FileHandle; stamp: string; directory: boolean }
interface Snapshot {
  entries: readonly FileEntry[]; branch: readonly SessionEntry[]; leafId: string | null; sourceRevision: string
  contextEntries?: readonly SessionEntry[]
  contextById?: ReadonlyMap<string, SessionEntry>
  displayBranch?: readonly SessionEntry[]
  displayEdits?: ReadonlySet<string>
  displayToolIds?: ReadonlySet<string>
  landmarks?: HistoryLandmark[]
  ancestry?: HistoryAncestry
  tools?: ReadonlyMap<string, HistoryToolLink>
  imageSource?: ReadonlySet<string>
  liveIndex?: HistoryLiveIndex
  fingerprints?: { text?: string[]; media?: string[] }
}
/** Node-private SDK payload; only the reader's bounded projections enter G1. */
export interface NativeHistorySourceSnapshot {
  readonly sessionId: string
  readonly entries: readonly FileEntry[]
  readonly branch: readonly SessionEntry[]
  /** Active SDK context in Pi order. Pi supplies original entries; injected
   * sources may provide display replacements at an existing physical ID. */
  readonly contextEntries?: readonly SessionEntry[]
  readonly leafId: string | null
  readonly sourceRevision: string
  /** Reserved for Bridge's reviewed SDK membership: stable lists and entry bodies. */
  readonly immutableEntries?: true
}
export type NativeHistorySource = (sessionPath: string, assertCurrent: () => void) => Promise<NativeHistorySourceSnapshot>
const textImageSource: ReadonlySet<string> = new Set()

type MediaMode = 'text' | 'selected' | 'selected-helper'
interface HistoryTransfer {
  mode: MediaMode; publication: HistoryPublication
  key: string; id: string; snapshot: Snapshot
  readonly assistantImagePrivacy: HistoryAssistantImagePrivacy
  pendingRow?: { index: number; row: EncodedHistoryRow }
  baseRevision: string | null; prefix: number; next: number
  assertCurrent: () => void
}

interface CompletedTransfer {
  key: string; sourceRevision: string; snapshot: Snapshot; mode: MediaMode; publication: HistoryPublication
}
interface HistoryCompletion { key?: string; base?: CompletedTransfer; pending?: object }
function rememberLast(completion: HistoryCompletion, candidate: CompletedTransfer): void {
  const token = completion.pending = {}
  candidate.publication.whenLastPublished(reusable => {
    if (completion.pending !== token) return
    // The peer can now hold a lossy projection with the same revision as the old base.
    completion.base = reusable ? candidate : undefined
    completion.pending = undefined
  })
}

// Retained guards capture only the caller's checks, not the request, snapshot,
// or preview helper from the projection that created them.
function historyGuard(check: () => void, assertSelected?: () => void): () => void {
  return assertSelected ? () => { check(); assertSelected() } : check
}

function historyIndexGuard(state: { current: boolean }, check: () => void, selected: () => void): () => void {
  return () => { check(); selected(); if (!state.current) fail() }
}

const historyKey = (target: NativeConversationTarget) => JSON.stringify([target.cwd, target.sessionPath, target.sessionId, target.selectionRevision])

function readerGuards(life: { retired: boolean; closeUnknown: boolean }) {
  return scopedHistoryGuards(() => {
    if (life.retired || life.closeUnknown) throw new NativeHistoryReadError(life.closeUnknown)
  })
}

interface CachedSnapshot {
  cwd: string; sessionId: string; sessionPath: string; rootIdentity: string; sourceStamp: string; snapshot: Snapshot
}

/** Injected ordinary interactive history uses the original AgentBridge manager.
 * Without injection, retain explicit-root read-only v2/v3 history below.
 * Resolve configured SDK root aliases and pin the first root's
 * dev/ino across requests. Linux anchors child opens via procfs; macOS uses
 * O_NOFOLLOW_ANY. On Windows, Node lacks O_NOFOLLOW: verify each name,
 * the canonical path and the actual source FD before and after reading.
 * These software checks do not isolate concurrent filesystem mutations.
 * Only a root replacement retires the reader; selection changes cancel one read.
 * Shutdown waits for each request's actual closes.
 */
export class NativeHistoryReader {
  private readonly root: string
  private readonly life = { retired: false, closeUnknown: false }
  private readonly ownerGuard = readerGuards(this.life)
  private rootIdentity: string | undefined
  private readonly pending = new Set<Promise<unknown>>()
  private readonly unknownCloses = new Set<FileHandle>()
  // One fully verified source; raw SDK entries stay private to projections.
  // Every request still opens/rechecks/closes the actual source.
  private cachedSnapshot: CachedSnapshot | undefined
  // Pure indexes follow the immutable SDK snapshot. Transfers, publication
  // guards and completed baselines below still belong to one selection.
  private sdkSnapshots = new WeakMap<NativeHistorySourceSnapshot, { cwd: string; sessionPath: string; snapshot: Snapshot }>()
  // Undefined is standalone/legacy mode; null is a real choice with no file.
  private sdkSelection: { key: string | null | undefined; current: boolean } = { key: undefined, current: true }
  private transfer: HistoryTransfer | undefined
  private completion: HistoryCompletion = {}
  private transferRequest?: { key: string }

  constructor(sdkAgentDir: string, private readonly source?: NativeHistorySource) {
    // A Windows CLI root can use forward slashes; discovery emits native paths.
    if (!source && sep === '\\' && text(sdkAgentDir)) sdkAgentDir = sdkAgentDir.replaceAll('/', sep)
    if (!source && (!text(sdkAgentDir) || !isAbsolute(sdkAgentDir) || resolve(sdkAgentDir) !== sdkAgentDir)) throw new TypeError('Explicit SDK root required')
    this.root = sdkAgentDir
  }

  /** Host-only: release the lost selection's keepers, leaving actual work in pending. */
  selectSdkSource(target: NativeConversationTarget | null): void {
    if (!this.source || this.life.retired) return
    const key = target?.sessionPath && target.sessionId ? historyKey(target) : null
    if (key === this.sdkSelection.key) return
    this.sdkSelection.current = false
    this.sdkSelection = { key, current: true }
    if (this.transfer?.key !== key) this.transfer = undefined
    this.completion = {}
    if (this.transferRequest?.key !== key) this.transferRequest = undefined
  }

  private canKeepSdkSource(key: string): boolean {
    return this.sdkSelection.key === undefined || this.sdkSelection.key === key
  }

  retire(): void {
    this.life.retired = true; this.cachedSnapshot = undefined; this.sdkSnapshots = new WeakMap()
    this.transfer = undefined; this.completion = {}; this.transferRequest = undefined
  }

  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
    if (this.unknownCloses.size) throw new NativeHistoryReadError(true)
  }

  page(params: NativeHistoryPageParams, assertCurrent: () => void,
    images?: { assertSelected: () => void; jpeg?: HistoryJpegEncoder }): Promise<NativeHistoryResponses['session.history.page']> {
    return this.run(async check => {
      const p = validateNativeHistoryParams('session.history.page', params)
      if (p.transfer) return this.transferPage(p, check, images)
      const current = historyGuard(check, images?.assertSelected)
      const snapshot = await this.snapshot(p.target, current)
      current()
      if (p.sourceRevision !== null && p.sourceRevision !== snapshot.sourceRevision) {
        return { target: p.target, sourceInvalidated: true as const }
      }
      const total = snapshot.branch.length
      // Confirm the mounted branch without projecting rows or decoding media.
      // Outstanding live identities still need this selection's SDK evidence.
      if (this.source && p.cachedRevision === snapshot.sourceRevision) {
        const liveMatches = p.liveProbes?.length ? historyLiveEvidence(
          await this.liveIndex(snapshot, p.target, current, historyCheckpoint(current)), 0, 0, p.liveProbes) : undefined
        current()
        return { target: p.target, sourceRevision: snapshot.sourceRevision,
          retainedWindow: { total, leafId: snapshot.leafId }, ...(liveMatches && { liveMatches }) }
      }
      const wanted = p.toolResult ?? p.anchorEntryId
      const anchor = wanted === undefined ? undefined
        : (await this.ancestry(snapshot, current, historyCheckpoint(current))).firstPosition(wanted)
      current()
      if (anchor === -1) return { target: p.target, sourceInvalidated: true as const }
      if (p.limit === null) return fail() // The protocol allows null only with transfer.
      const end = anchor === undefined ? p.before ?? total : Math.min(total, anchor + p.limit)
      if (end > total) return fail()
      if (p.toolResult !== undefined) {
        return (await this.projectRange(snapshot, p, end - 1, end, current, images)).response
      }
      return (await this.projectRange(snapshot, p, Math.max(0, end - p.limit), end, current, images, undefined, anchor)).response
    }, assertCurrent)
  }

  private async transferPage(p: NativeHistoryPageParams, check: () => void,
    images?: { assertSelected: () => void; jpeg?: HistoryJpegEncoder }): Promise<NativeHistoryPageResponse> {
    const request = p.transfer!
    const key = historyKey(p.target)
    let state: HistoryTransfer
    if (request.snapshotId === null) {
      const guard = historyGuard(check, images?.assertSelected)
      guard() // A stale root must not take the slot from a current selection.
      if (!this.canKeepSdkSource(key)) return fail()
      const admission = { key }
      this.transferRequest = admission
      this.transfer = undefined
      if (this.completion.key !== key) this.completion = { key }
      const current = () => { guard(); if (this.transferRequest !== admission) fail() }
      const checkpoint = historyCheckpoint(current)
      try {
        const snapshot = await this.snapshot(p.target, current)
        current()
        const mode: MediaMode = !images ? 'text' : images.jpeg ? 'selected-helper' : 'selected'
        const publication = new HistoryPublication()
        publication.accept(check, images?.assertSelected)
        state = { key, id: `history-${randomUUID()}`, snapshot, baseRevision: null,
          prefix: 0, next: 0, mode, publication, assertCurrent: guard, assistantImagePrivacy: new WeakMap() }
        if (p.context && snapshot.branch.length && snapshot.contextEntries?.length) {
          const { response } = await this.projectRange(snapshot, p, 0, snapshot.contextEntries.length, current,
            undefined, state, undefined, guard, true)
          current()
          historyPublications.set(response, publication)
          this.transfer = state
          return response
        }
        const previous = this.completion.base
        let base = previous?.key === key && previous.mode === mode && request.baseRevision === previous.sourceRevision
          && previous.publication.reusable() ? previous : undefined
        let prefix = 0
        if (base) {
          // Matching mode and the base's current publication guards above also
          // apply to identity reuse. Context changes get a distinct Snapshot.
          // Only a delivered base needs raw comparison evidence on refresh.
          if (base.snapshot === snapshot) prefix = snapshot.branch.length
          else {
            const previous = await this.fingerprints(base.snapshot, mode, current, checkpoint)
            const next = await this.fingerprints(snapshot, mode, current, checkpoint)
            prefix = await batchHistory(scanHistoryPrefix(previous.fingerprints, next.fingerprints, next.branch), checkpoint)
          }
        }
        current()
        // A final write may retire the base while the prefix scan yields.
        if (base && (this.completion.base !== base || !base.publication.reusable())) { base = undefined; prefix = 0 }
        if (prefix && base && mode !== 'text') publication.borrow(base.publication)
        state.baseRevision = base?.sourceRevision ?? null
        state.prefix = state.next = prefix
        this.transfer = state
      } finally { if (this.transferRequest === admission) this.transferRequest = undefined }
    } else {
      const active = this.transfer
      if (!active || active.key !== key || active.id !== request.snapshotId
        || active.next !== request.offset || active.baseRevision !== request.baseRevision
        || active.snapshot.sourceRevision !== p.sourceRevision) return fail()
      state = active
    }
    // Match exact continuation identity before evaluating/retiring its state.
    // A rejected stale request has no authority over another stream or base.
    const checkPublication = () => {
      try { state.publication.current() }
      catch (error) { if (this.transfer === state) this.transfer = undefined; throw error }
    }
    checkPublication()
    // Only a root admits a mode. A selected continuation must still have a
    // live selection of its own, even when its window contains no media.
    if (state.mode === 'text') images = undefined
    else if (!images || (state.mode === 'selected-helper' && !images.jpeg)) return fail()
    else if (state.mode === 'selected' && images.jpeg) images = { assertSelected: images.assertSelected }
    const chunkGuard = request.snapshotId === null ? state.assertCurrent : historyGuard(check, images?.assertSelected)
    const offset = state.next
    const current = () => {
      if (this.transfer !== state || state.next !== offset) fail()
      checkPublication()
      chunkGuard()
    }
    current()
    const { response, pendingRow } = await this.projectRange(state.snapshot, p, offset,
      Math.min(state.snapshot.branch.length, offset + (p.limit ?? state.snapshot.branch.length)), current, images,
      state, undefined, chunkGuard)
    current()
    if (request.snapshotId !== null) state.publication.accept(check, images?.assertSelected)
    historyPublications.set(response, state.publication)
    state.next = response.page.end
    state.pendingRow = pendingRow
    if (response.transfer!.done) {
      // A queued or dropped final reply leaves the last delivered base intact.
      rememberLast(this.completion, { key, sourceRevision: state.snapshot.sourceRevision, snapshot: state.snapshot,
        mode: state.mode, publication: state.publication })
      this.transfer = undefined
    }
    return response
  }

  private async projectRange(snapshot: Snapshot, p: NativeHistoryPageParams, lower: number, upper: number,
    check: () => void, images?: { assertSelected: () => void; jpeg?: HistoryJpegEncoder },
    transfer?: HistoryTransfer, anchor?: number, publicationCheck = check, context = false) {
    const checkpoint = historyCheckpoint(check)
    // The cold display lane only visits the requested tail. Full ancestry,
    // live conflicts, tools and media are resolved after the first publication.
    const preview = !!(p.windowPreview && this.source)
    const branch = context ? snapshot.contextEntries! : preview ? snapshot.branch
      : await this.displayBranch(snapshot, check, checkpoint)
    const contextRows = preview ? await this.tailContext(snapshot, lower, upper, checkpoint) : undefined
    const total = branch.length
    const derived = context || preview ? undefined : await this.derive(snapshot, !!images, check, checkpoint)
    const liveIndex = !derived || p.liveProbes === undefined ? undefined
      : await this.liveIndex(snapshot, p.target, check, checkpoint)
    check()
    const responseFor = (rows: WireEntry[], start: number, end: number): NativeHistoryPageResponse => ({
      target: p.target, sourceRevision: snapshot.sourceRevision,
      page: { entries: rows, toolResults: [], start, end, total, leafId: snapshot.leafId, mode: 'build' },
      ...(liveIndex && p.liveProbes ? { liveMatches: historyLiveEvidence(liveIndex, start, end, p.liveProbes) } : {}),
      ...(context ? { context: true as const } : {}),
      ...(preview ? { windowPreview: true as const } : {}),
      ...(transfer ? { transfer: { snapshotId: transfer.id, baseRevision: transfer.baseRevision, prefix: transfer.prefix,
        offset: context ? 0 : start, next: context ? 0 : end, total: snapshot.branch.length, done: !context && end === total } } : {})
    })
    // Many physical tool entries can sit between two adjacent bubbles.
    // Resolve both ends on this branch and extend only to the visible reply.
    if (anchor !== undefined && p.throughEntryId !== undefined) {
      const through = derived?.positions.get(p.throughEntryId)
      if (through !== undefined && through >= upper) {
        lower = anchor
        upper = through + 1
      }
    }
    const seed = responseFor([], upper, upper)
    const evidence = new Map(seed.liveMatches?.map(match => [match.entryId, match.inputId]))
    const liveCost = (index: number) => {
      const match = liveIndex?.pagePositions.get(index)
      return match && evidence.get(match.entryId) !== match.inputId ? 1 + Buffer.byteLength(JSON.stringify({
        entryId: match.entryId, position: match.position, inputId: match.inputId
      })) : 0
    }
    const project = (index: number) => {
      if (!context && transfer?.pendingRow?.index === index) return transfer.pendingRow.row
      const raw = branch[index]!
      const entry = contextRows?.get(raw.id) ?? raw
      const row = visible(entry, derived?.timings.get(entry.id), true, context || preview)
      const link = derived?.tools.get(entry.id)
      const summary = row.message?.role === 'toolResult' && link ? historyToolSummary(link, p.target.cwd, !p.windowed || p.toolResult === entry.id) : undefined
      const change = row.message && (link?.name === 'edit' || link?.name === 'write')
        ? captureHistoryFileChange(p.target.cwd, link, row.message) : undefined
      const encoded = encodeHistoryRow(row, summary, change)
      const content = entry.type === 'message' && (entry.message.role === 'user' || entry.message.role === 'toolResult' && !!link)
        ? entry.message.content : undefined
      encoded.media = !!images && !!derived && !derived.imageSource.has(entry.id)
        && Array.isArray(content) && (isImageGenerationHistory(link?.name) || content.some(part => record(part) && part.type === 'image'))
      return encoded
    }
    const checkImages = derived && images && historyGuard(historyGuard(publicationCheck, transfer?.assertCurrent), images.assertSelected)
    let projectionLost = false
    const prepared = new Map<number, EncodedHistoryRow>()
    // Keep the entire requested interval on jumps and overlaps: trimming
    // its front could skip unseen entries. G1 chunks the logical response.
    const windowed = !!(p.windowed && this.source)
    const exactWindow = windowed && (p.before !== null || anchor !== undefined)
    // An append can push the entire visible conversation out of the last
    // 80 SDK entries. Locate its top in this snapshot, never by old offsets.
    const tailFrom = p.tailFromEntryId === undefined ? undefined : derived?.positions.get(p.tailFromEntryId)
    if (tailFrom !== undefined) lower = Math.min(lower, tailFrom)
    const pack = async (forward: boolean, from: number) => {
      const fit = historyFrameBudget(seed)
      let mediaBytes = 0
      const rows: EncodedHistoryRow[] = []
      let pendingRow: HistoryTransfer['pendingRow']
      let needsMessage = windowed && !exactWindow
      let index = forward ? from : upper - 1
      while (index >= lower && index < upper) {
        const pause = checkpoint(); if (pause) await pause
        const row = prepared.get(index) ?? project(index)
        const cost = liveCost(index)
        if (anchor !== undefined) prepared.set(index, row)
        // A trailing timing receipt or tool result alone would leave Latest
        // blank. Include its nearest message even when that row spans frames.
        if (!exactWindow && !fit(row, rows.length, cost, mediaBytes) && !needsMessage
          && (tailFrom === undefined || index < tailFrom)) {
          pendingRow = { index, row }
          break
        }
        if (row.row.message?.role === 'user' || row.row.message?.role === 'assistant') needsMessage = false
        // Derive pixels once, after admitting the text. Charge this complete
        // row before adding another; a large final row uses response chunks.
        if (row.media && derived && checkImages) {
          const entry = branch[index]!
          try {
            checkImages()
            row.imageField = await historyImageField(entry, row.row, derived.timings.get(entry.id),
              derived.tools.get(entry.id), derived.imageSource, check, images?.jpeg, transfer?.assistantImagePrivacy, checkpoint,
              windowed && p.toolResult === undefined)
          } catch { check(); projectionLost = true }
          row.media = false
        }
        if (row.imageField) mediaBytes += Buffer.byteLength(row.imageField)
        rows.push(row)
        index += forward ? 1 : -1
      }
      return { rows: forward ? rows : rows.reverse(), start: forward ? from : index + 1,
        end: forward ? index : upper, pendingRow: forward ? pendingRow : undefined }
    }
    // Reverse traversal admits the maximal context/latest tail. Legacy anchors
    // retain their exact row even when a dense newer tail exhausts the frame.
    let packed = await pack(!context && (!!transfer || anchor !== undefined && anchor < lower + Math.ceil((upper - lower) / 2)), lower)
    if (anchor !== undefined && (anchor < packed.start || anchor >= packed.end)) packed = await pack(true, anchor)
    const { rows, start, end, pendingRow } = packed
    if (context) await this.contextTools(branch, start, end, rows, p.target.cwd, check, checkpoint)
    const entries = rows.map(row => row.row)
    const response = responseFor(entries, start, end)
    if (derived) markFileChangeHistoryPage(response)
    check()
    registerEncodedHistoryPage(response, rows, checkImages, windowed ? p.windowKeys : undefined)
    // Context is a preview; only losses in the full transfer disqualify its
    // fingerprints. Large rows still use the normal G1 chunk transport.
    if (!context && transfer && projectionLost) transfer.publication.canReuse = false
    return { response, pendingRow }
  }

  private async contextTools(branch: readonly SessionEntry[], start: number, end: number, rows: EncodedHistoryRow[],
    cwd: string, check: () => void, checkpoint: HistoryCheckpoint) {
    if (!rows.some(({ row }) => row.message?.role === 'toolResult')) return
    // Use only the byte-admitted SDK tail. A result whose call is missing or
    // opaque keeps its physical slot without supplying a speculative outcome.
    const window = branch.slice(start, end)
    const { wanted, positions } = await batchHistory(scanHistoryBranch(window), checkpoint)
    const tools = await batchHistory(scanHistoryTools(window, wanted), checkpoint)
    check()
    const visibleCalls = new Map<number, Map<unknown, unknown>>()
    for (const [index, encoded] of rows.entries()) {
      const { message } = encoded.row
      if (message?.role !== 'toolResult') continue
      const pause = checkpoint(); if (pause) await pause
      const link = tools.get(encoded.row.id)
      const owner = link ? positions.get(link.assistantEntryId) : undefined
      // The raw scan detects tool ambiguity; also require the actual call to
      // have survived row projection (privacy checks and per-row budgets).
      let calls = owner === undefined ? undefined : visibleCalls.get(owner)
      if (owner !== undefined && !calls) {
        visibleCalls.set(owner, calls = new Map())
        const parts = rows[owner]?.row.message?.content
        if (Array.isArray(parts)) for (const part of parts) if (part.type === 'toolCall') calls.set(part.id, part.name)
      }
      if (!link || calls?.get(message.toolCallId) !== link.name) {
        rows[index] = encodeHistoryRow(historySlot(window[index]!))
        continue
      }
      encoded.contextToolName = link.name
      encoded.output = historyToolSummary(link, cwd)
    }
  }

  /** Pi normally returns the original entries. A context edit can replace a
   * physical message; search from the tail without building a full lookup. */
  private async tailContext(snapshot: Snapshot, lower: number, upper: number, checkpoint: HistoryCheckpoint) {
    if (snapshot.contextById || !snapshot.contextEntries?.length) return snapshot.contextById
    const wanted = new Set(snapshot.branch.slice(lower, upper).filter(e => e.type === 'message').map(e => e.id))
    const rows = new Map<string, SessionEntry>()
    for (let i = snapshot.contextEntries.length - 1; wanted.size && i >= 0; i--) {
      const pause = checkpoint(); if (pause) await pause
      const entry = snapshot.contextEntries[i]!
      if (wanted.delete(entry.id)) rows.set(entry.id, entry)
    }
    return rows
  }

  private async contextById(snapshot: Snapshot, check: () => void, checkpoint: HistoryCheckpoint) {
    if (snapshot.contextById || !snapshot.contextEntries?.length) return snapshot.contextById
    const current = await batchHistory((function* () {
      const entries = new Map<string, SessionEntry>()
      for (const entry of snapshot.contextEntries!) { yield; entries.set(entry.id, entry) }
      return entries
    })(), checkpoint)
    check()
    return snapshot.contextById ??= current
  }

  private async displayBranch(snapshot: Snapshot, check: () => void, checkpoint: HistoryCheckpoint) {
    if (snapshot.displayBranch) return snapshot.displayBranch
    const context = await this.contextById(snapshot, check, checkpoint)
    if (!context) return snapshot.branch
    // Check only SDK context IDs against the normal ancestry pass. Same-object
    // membership (Pi) needs no extra branch traversal or copy.
    const { positions } = await this.ancestry(snapshot, check, checkpoint)
    const { branch, edits, toolIds } = await batchHistory((function* () {
      const edits = new Set<string>(), toolIds = new Set<string>()
      let replacement: SessionEntry[] | undefined
      for (const [id, entry] of context) {
        yield
        const position = positions.get(id)
        if (position === undefined || snapshot.branch[position] === entry) continue
        edits.add(id)
        if (entry.type === 'message' && entry.message.role === 'toolResult') toolIds.add(entry.message.toolCallId)
        replacement ??= snapshot.branch.slice()
        replacement[position] = entry
      }
      return { branch: replacement ?? snapshot.branch, edits, toolIds }
    })(), checkpoint)
    check()
    if (!snapshot.displayBranch) {
      snapshot.displayBranch = branch
      snapshot.displayEdits = edits
      snapshot.displayToolIds = toolIds
    }
    return snapshot.displayBranch
  }

  private async fingerprints(snapshot: Snapshot, mode: MediaMode, check: () => void, checkpoint: HistoryCheckpoint) {
    const kind = mode === 'text' ? 'text' : 'media'
    const branch = await this.displayBranch(snapshot, check, checkpoint)
    const { timings, tools, imageSource } = await this.derive(snapshot, kind === 'media', check, checkpoint)
    const cache = snapshot.fingerprints ??= {}
    if (!cache[kind]) {
      const fingerprints = await batchHistory(scanHistoryFingerprints(branch, timings, tools, imageSource), checkpoint)
      check()
      cache[kind] ??= fingerprints
    }
    return { fingerprints: cache[kind], branch }
  }

  private async ancestry(snapshot: Snapshot, check: () => void, checkpoint: HistoryCheckpoint) {
    if (snapshot.ancestry) return snapshot.ancestry
    const ancestry = await batchHistory(scanHistoryBranch(snapshot.branch), checkpoint)
    check()
    return snapshot.ancestry ??= ancestry
  }

  private async liveIndex(snapshot: Snapshot, target: NativeHistoryTarget, check: () => void, checkpoint: HistoryCheckpoint) {
    if (snapshot.liveIndex) return snapshot.liveIndex
    const { positions } = await this.ancestry(snapshot, check, checkpoint)
    const index = await batchHistory(scanHistoryLiveEvidence(snapshot.entries, snapshot.branch, target, positions), checkpoint)
    check()
    return snapshot.liveIndex ??= index
  }

  private async derive(snapshot: Snapshot, media: boolean, check: () => void, checkpoint: HistoryCheckpoint) {
    const { positions, timings, wanted, edited } = await this.ancestry(snapshot, check, checkpoint)
    check()
    const branch = await this.displayBranch(snapshot, check, checkpoint)
    const tools = snapshot.tools ?? await batchHistory(scanHistoryTools(branch,
      snapshot.displayToolIds?.size ? new Set([...wanted, ...snapshot.displayToolIds]) : wanted), checkpoint)
    check()
    snapshot.tools ??= tools
    const imageSource = !media ? textImageSource : snapshot.imageSource ?? (
      snapshot.displayEdits?.size ? new Set([...edited, ...snapshot.displayEdits]) : edited)
    check()
    if (media) snapshot.imageSource ??= imageSource
    return { positions, timings, tools, imageSource }
  }

  index(params: NativeHistoryIndexParams, assertCurrent: () => void): Promise<NativeHistoryResponses['session.history.index']> {
    return this.run(async check => {
      const p = validateNativeHistoryParams('session.history.index', params)
      const transfer = p.snapshotId === undefined ? undefined : this.transfer
      if (p.snapshotId !== undefined && (!transfer || transfer.key !== historyKey(p.target)
        || transfer.id !== p.snapshotId || transfer.snapshot.sourceRevision !== p.sourceRevision)) return fail()
      // During projection verify the active transfer. After projection the
      // index only needs its original scope; the body can finish independently.
      const selected = transfer ? historyIndexGuard(this.sdkSelection, check, transfer.assertCurrent) : check
      const current = transfer ? () => {
        selected()
        if (this.transfer !== transfer) fail()
      } : check
      current()
      const snapshot = transfer?.snapshot ?? await this.snapshot(p.target, current)
      current()
      if (p.sourceRevision !== null && p.sourceRevision !== snapshot.sourceRevision) {
        return { target: p.target, sourceInvalidated: true as const }
      }
      const landmarks: HistoryLandmark[] = snapshot.landmarks ?? []
      const checkpoint = historyCheckpoint(current)
      if (!snapshot.landmarks) {
        const context = await this.contextById(snapshot, current, checkpoint)
        for (const [entryIndex, raw] of snapshot.branch.entries()) {
          const pause = checkpoint(); if (pause) await pause
          const entry = context?.get(raw.id) ?? raw
          if (entry.type !== 'message' || entry.message.role !== 'user') continue
          // Image-only user entries still have real landmarks, with no image data.
          const snippet = userSnippet(entry.message)
          const timestamp: unknown = entry.message.timestamp
          if (timestamp !== undefined && !clock(timestamp)) return fail()
          landmarks.push({ entryId: entry.id, entryIndex, ordinal: landmarks.length + 1,
            snippet, timestamp: entry.timestamp,
            ...(timestamp === undefined ? {} : { messageTimestamp: timestamp }) })
        }
      }
      current()
      snapshot.landmarks ??= landmarks
      const start = p.cursor ?? 0
      if (start > landmarks.length) return fail()
      const end = Math.min(landmarks.length, start + (p.limit ?? landmarks.length))
      const response = { target: p.target, sourceRevision: snapshot.sourceRevision,
        index: { sessionPath: p.target.sessionPath, leafId: snapshot.leafId,
          totalEntries: snapshot.branch.length, landmarks: [] as HistoryLandmark[] },
        indexPage: { start, end, total: landmarks.length } }
      // A large ID changes only its own frame. Pack from the frozen source,
      // without copying the tail or imposing the previous page's row count.
      registerEncodedHistoryIndex(response, landmarks)
      current()
      if (transfer) {
        const publication = new HistoryPublication()
        publication.accept(selected)
        historyPublications.set(response, publication)
      }
      return response
    }, assertCurrent)
  }

  /** Explicit Task-page refresh only. Shares the history keeper, FD admission,
   * full selected branch and actual-close/shutdown gates; no runtime restoration. */
  taskDisplay(target: NativeHistoryTarget, assertCurrent: () => void): Promise<NativeP4PersistedTaskDisplay> {
    return this.run(async check => {
      const p = validateNativeHistoryParams('session.history.index', { target, sourceRevision: null })
      const snapshot = await this.snapshot(p.target, check)
      check()
      const tasks = branchTasks(snapshot.branch)
      check()
      return { status: 'persisted-display' as const, target: p.target,
        sourceRevision: snapshot.sourceRevision, leafId: snapshot.leafId, tasks }
    }, assertCurrent)
  }

  /** Only an explicit composer recall materializes originals, never a page or thumbnail. */
  recall(target: NativeHistoryTarget, entryId: string, assertCurrent: () => void) {
    return this.run(async check => {
      const snapshot = await this.snapshot(target, check)
      const checkpoint = historyCheckpoint(check)
      const { positions, firstPosition, edited } = await this.ancestry(snapshot, check, checkpoint)
      const position = positions.get(entryId)
      if (position === undefined || firstPosition(entryId) !== position || edited.has(entryId)) return fail()
      const branch = await this.displayBranch(snapshot, check, checkpoint)
      check()
      if (snapshot.displayEdits?.has(entryId)) return fail()
      return historyUserDraft(branch[position]!) ?? fail()
    }, assertCurrent)
  }

  private run<T>(operation: (check: () => void) => Promise<T>, assertCurrent: () => void): Promise<T> {
    // Image receipts and publication checks may outlive this request. Capture
    // the reader's liveness bits, not its active operation or cached SDK graph.
    const check = this.ownerGuard(assertCurrent)
    try { check() } catch (error) { return Promise.reject(error) }
    // Start after registration: retirement always sees the admitted real work.
    const promise = Promise.resolve().then(() => { check(); return operation(check) }).catch((error: unknown) => {
      // JSON/FS/SDK errors may embed transcript text or private local paths.
      throw error instanceof NativeHistoryReadError ? error : new NativeHistoryReadError()
    })
    this.pending.add(promise)
    void promise.then(() => this.pending.delete(promise), () => this.pending.delete(promise))
    return promise
  }

  private async snapshot(target: NativeHistoryTarget, check: () => void): Promise<Snapshot> {
    check()
    if (this.source) {
      const source = await this.source(target.sessionPath, check)
      check()
      const { sessionId, entries, branch, contextEntries, leafId, sourceRevision } = source
      if (sessionId !== target.sessionId) return fail()
      // Only the SDK seam promises stable membership and immutable bodies.
      // Custom sources may reuse and mutate both arrays and their shared rows.
      if (source.immutableEntries !== true) return structuredClone({ entries, branch, contextEntries, leafId, sourceRevision })
      const { cwd, sessionPath } = target
      const selected = this.canKeepSdkSource(historyKey(target))
      const cached = selected && this.sdkSnapshots.get(source)
      // Live identity evidence also depends on the exact worktree and path.
      if (cached && cached.cwd === cwd && cached.sessionPath === sessionPath) return cached.snapshot
      const snapshot = { entries, branch, contextEntries, leafId, sourceRevision }
      if (selected) this.sdkSnapshots.set(source, { cwd, sessionPath, snapshot })
      return snapshot
    }
    for (let attempt = 0; ; attempt++) {
      try { return await this.readSnapshot(target, check) }
      catch (error) {
        check()
        if (!(error instanceof HistorySourceChanged) || attempt >= 2) throw error
      }
    }
  }

  private async readSnapshot(target: NativeHistoryTarget, check: () => void): Promise<Snapshot> {
    const platform = process.platform
    const windows = platform === 'win32'
    if (!windows && ((platform !== 'linux' && platform !== 'darwin') || !constants.O_NOFOLLOW || !constants.O_DIRECTORY)) return fail()
    const flags = windows ? constants.O_RDONLY : constants.O_RDONLY | constants.O_NONBLOCK
      | (platform === 'darwin' ? DARWIN_NOFOLLOW_ANY : constants.O_NOFOLLOW)
    if (!isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd || !isAbsolute(target.sessionPath)
      || resolve(target.sessionPath) !== target.sessionPath) return fail()
    const bucket = sessionDiscoveryDirectory(target.cwd, this.root)
    const name = basename(target.sessionPath)
    if (dirname(target.sessionPath) !== bucket || !name.endsWith('.jsonl') || (windows && name.includes(':'))) return fail()
    const root = await realpath(this.root)
    check()
    const resolvedBucket = sessionDiscoveryDirectory(target.cwd, root)
    const volume = parse(root).root // /, drive root or UNC share
    const paths = [volume]
    for (const segment of root.slice(volume.length).split(sep)) if (segment) paths.push(join(paths.at(-1)!, segment))
    paths.push(join(root, 'sessions'), resolvedBucket, join(resolvedBucket, name))
    const verifyRoot = (path: string, stat: BigIntStats): void => {
      if (path === root && this.rootIdentity !== undefined
        && (this.rootIdentity !== `${stat.dev}:${stat.ino}` || !stat.isDirectory())) {
        this.retire()
        return fail()
      }
    }
    const opened: HistoryPath[] = []
    const verify = (source: HistoryPath, stat: BigIntStats): void => {
      verifyRoot(source.path, stat)
      if (source.directory ? !stat.isDirectory() : !stat.isFile()) return fail()
      if (sourceStamp(stat) !== source.stamp) {
        if (!source.directory) throw new HistorySourceChanged()
        return fail()
      }
    }
    const recheck = async () => {
      for (const source of opened) {
        check()
        if (source.handle) verify(source, await source.handle.stat({ bigint: true }))
        check()
        verify(source, await lstat(source.path, { bigint: true }))
      }
      check()
      const file = opened.at(-1)!.path
      if (windows && await realpath(file) !== file) return fail()
      check()
      if (await realpath(this.root) !== root) { this.retire(); return fail() }
      check()
    }
    let bytes: Buffer | undefined
    let cached: CachedSnapshot | undefined
    let verifiedStamp: string | undefined
    try {
      for (const [index, path] of paths.entries()) {
        check()
        const parent = opened.at(-1)?.handle
        const anchored = platform === 'linux' && parent ? `/proc/self/fd/${parent.fd}/${basename(path)}` : path
        const named = await lstat(anchored, { bigint: true })
        check()
        verifyRoot(path, named)
        const directory = index < paths.length - 1
        if (directory ? !named.isDirectory() : !named.isFile()) return fail()
        const source: HistoryPath = { path, stamp: sourceStamp(named), directory }
        opened.push(source)
        // Win32 has no O_DIRECTORY. Keep directory lstat identities and use a
        // read-only file handle for the actual bytes, including on cache hits.
        if (!windows || !directory) {
          source.handle = await open(anchored, flags | (directory ? constants.O_DIRECTORY : 0))
          check()
          verify(source, await source.handle.stat({ bigint: true }))
        }
        if (path === root) this.rootIdentity ??= `${named.dev}:${named.ino}`
        check()
      }
      const source = opened.at(-1)!
      const handle = source.handle!
      if (windows) await recheck()
      const size = (await handle.stat({ bigint: true })).size
      check()
      if (size <= 0n) return fail()
      verifiedStamp = source.stamp
      cached = this.cachedSnapshot
      if (cached && (cached.cwd !== target.cwd || cached.sessionId !== target.sessionId
        || cached.sessionPath !== target.sessionPath || cached.rootIdentity !== this.rootIdentity
        || cached.sourceStamp !== verifiedStamp)) cached = undefined
      if (!cached) {
        // Drop the old branch before reading a changed/replaced source, including
        // a failed parse. A later restoration must earn a fresh snapshot.
        this.cachedSnapshot = undefined
        const chunks: Buffer[] = []
        let count = 0n
        while (true) {
          check()
          const chunk = Buffer.alloc(64 * 1024)
          const { bytesRead } = await handle.read(chunk, 0, chunk.length, null)
          check()
          if (!bytesRead) break
          count += BigInt(bytesRead)
          if (count > size) throw new HistorySourceChanged()
          chunks.push(chunk.subarray(0, bytesRead))
        }
        if (count !== size) throw new HistorySourceChanged()
        if (count === 0n || count > BigInt(Number.MAX_SAFE_INTEGER)) return fail()
        bytes = Buffer.concat(chunks)
      }
      // Recheck before publishing; source activity and a cancelled selection
      // discard only this attempt. Root identity changes retire explicitly.
      await recheck()
    } finally {
      // Close all admitted handles even if an earlier close fails. Never retry an
      // unknown close or discard that handle, and never report clean shutdown.
      for (const source of opened.reverse()) {
        if (!source.handle) continue
        try { await source.handle.close() } catch { this.unknownCloses.add(source.handle); this.life.closeUnknown = true }
      }
      if (this.unknownCloses.size) {
        this.cachedSnapshot = undefined
        throw new NativeHistoryReadError(true)
      }
    }
    check()
    if (cached) return cached.snapshot
    if (!bytes || !verifiedStamp || !this.rootIdentity) return fail()
    const { SessionManager, parseSessionEntries } = await import('@earendil-works/pi-coding-agent')
    check()
    const entries = verifiedEntries(bytes, target, parseSessionEntries)
    check()
    // SDK session-manager: inMemory passes persist=false and these entries to
    // _loadEntries; v2 migration preserves persisted IDs/parents, and v3 is a
    // no-op. _rewriteFile exits for persist=false. _buildIndex retains each real
    // ID, chooses the last physical entry as leaf, and getBranch walks parentId.
    const manager = SessionManager.inMemory(target.cwd, undefined, entries)
    const leafId = manager.getLeafId()
    const branch = manager.getBranch()
    const sourceRevision = `nh1:${createHash('sha256').update(bytes).update('\0').update(JSON.stringify(leafId)).digest('hex')}`
    check()
    const snapshot = { entries, branch, leafId, sourceRevision }
    this.cachedSnapshot = { cwd: target.cwd, sessionId: target.sessionId, sessionPath: target.sessionPath,
      rootIdentity: this.rootIdentity, sourceStamp: verifiedStamp, snapshot }
    return snapshot
  }
}
