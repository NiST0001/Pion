import { createHash, randomUUID } from 'node:crypto'
import { constants, type BigIntStats } from 'node:fs'
import { lstat, open, realpath, type FileHandle } from 'node:fs/promises'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import { sessionDiscoveryDirectory } from '../../../main/agent/session-discovery'
import { sessionTasks, sessionTurnTimings } from '../../../main/agent/wire'
import type { NativeP4PersistedTaskDisplay } from '../../../shared/desktop-protocol/native-p4-tasks'
import type { TurnTiming } from '../../../shared/conversation-timing'
import { stripComputerUseAgentImages } from '../../../shared/computer-use-agent'
import { parseNativeHistoryParams } from '../../../shared/desktop-protocol/native-history'
import { historyLiveEvidence } from './history-live-evidence'
import { historyTransferFingerprints, historyTransferPrefix } from './history-transfer'
import { nativeDisplayPayload } from './display-payload'
import { assistantErrorKind, historyAssistantErrors } from './assistant-error'
import { attachHistoryUserImages, type HistoryJpegEncoder } from './history-user-images'
import { attachHistoryFileChanges, resolveHistoryTools } from './history-file-changes'
import { attachHistoryToolSummaries, historyToolSummary } from './tool-summary'
import type {
  NativeHistoryIndexParams, NativeHistoryIndexResponse, NativeHistoryPageParams,
  NativeHistoryPageResponse, NativeHistoryResponses, NativeHistoryTarget
} from '../../../shared/desktop-protocol/native-history'
import type { HistoryLandmark, WireContentPart, WireEntry, WireMessage, WireTextPart } from '../../../shared/types'
import { captureSnapshotThinkingSummary } from '../../../shared/responses-display-summary'

export type { NativeHistoryPageParams, NativeHistoryPageResponse, NativeHistoryIndexParams, NativeHistoryIndexResponse }

// Reserve envelope space within the existing 1 MiB Agent pipe frame. A smaller
// negotiated transport must apply its own final envelope check as well.
export const NATIVE_HISTORY_RESPONSE_BYTES = 1024 * 1024 - 16 * 1024
export class NativeHistoryReadError extends Error {
  constructor(readonly closeUnknown = false) { super('Native history unavailable') }
}
const fail = (): never => { throw new NativeHistoryReadError() }
// An ordinary append invalidates this attempt, not the connection's reader.
class HistorySourceChanged extends NativeHistoryReadError {}
const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const text = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && !v.includes('\0')
const identity = (v: unknown): v is string => text(v) && v.length <= 512
const clock = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v) && Number.isFinite(new Date(v).getTime())
const stamp = (s: BigIntStats): string => [s.dev, s.ino, s.mode, s.size, s.mtimeNs, s.ctimeNs].join(':')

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
      if (entry.type !== 'session' || (entry.version !== 2 && entry.version !== 3) || entry.cwd !== target.cwd || !identity(entry.id) || entry.id !== target.sessionId
        || !text(entry.timestamp) || !Number.isFinite(Date.parse(entry.timestamp))) return fail()
    } else {
      if (entry.type === 'session' || !identity(entry.id) || ids.has(entry.id)
        || !(entry.parentId === null || (identity(entry.parentId) && ids.has(entry.parentId)))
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

function visible(entry: SessionEntry, timing?: TurnTiming | null, displaySummary = false): WireEntry {
  // Every physical branch slot survives projection; opaque payloads stay local.
  const slot: WireEntry = { type: entry.type, id: entry.id, parentId: entry.parentId, timestamp: entry.timestamp }
  if (entry.type === 'compaction' && (typeof entry.summary !== 'string' || !identity(entry.firstKeptEntryId)
    || !Number.isSafeInteger(entry.tokensBefore) || entry.tokensBefore < 0)) return { ...slot, type: '_pion_omitted' }
  if (entry.type !== 'message') return slot
  const message = stripComputerUseAgentImages(entry.message)
  if (message.role !== 'user' && message.role !== 'assistant' && message.role !== 'toolResult') return slot
  // Reserved UI/auth envelopes remain opaque even when stored as a message.
  if ('widgetKey' in message || 'widgetLines' in message) return slot
  if (message.role === 'toolResult' && !identity(message.toolCallId)) return slot
  const parts: WireContentPart[] = []
  // Tool bodies stay local. The file card and summary have independent receipts.
  const showText = message.role !== 'toolResult'
  if (typeof message.content === 'string') {
    if (showText) parts.push({ type: 'text', text: message.content })
  }
  else if (Array.isArray(message.content)) {
    for (const part of message.content) {
      if (!record(part) || !text(part.type)) return fail()
      if ('widgetKey' in part || 'widgetLines' in part) return slot
      if (part.type === 'text') {
        if (typeof part.text !== 'string') return fail()
        if (showText) {
          parts.push({ type: 'text', text: part.text })
        }
      } else if (message.role === 'assistant' && part.type === 'toolCall') {
        if (!identity(part.id) || !identity(part.name)) continue
        // Actual SDK call identity only; arguments, details and images stay local.
        parts.push({ type: 'toolCall', id: part.id, name: part.name })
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
  if (!failed && !(summary && (summary.text || summary.partial)) && !parts.length
    && message.content.length !== 0 && message.role !== 'toolResult') return slot
  const projected: WireMessage = { role: message.role, content: parts, ...(timestamp === undefined ? {} : { timestamp }),
    ...(message.role === 'user' && timing !== undefined ? { _pionTurnTiming: timing } : {}),
    ...(message.role === 'toolResult' ? { toolCallId: message.toolCallId,
      ...(typeof message.isError === 'boolean' ? { isError: message.isError } : {}) } : {}) }
  if (message.role === 'assistant' && message.stopReason !== undefined) {
    if (!['pending', 'stop', 'length', 'toolUse', 'error', 'aborted', 'deferred'].includes(message.stopReason)) return fail()
    projected.stopReason = message.stopReason
    if (failed) historyAssistantErrors.set(projected, assistantErrorKind(message.errorMessage))
  }
  return { ...slot, message: projected }
}
const messageText = (entry: WireEntry): string => ((entry.message?.content ?? []) as WireTextPart[]).map(part => part.text ?? '').join('\n')
function messageSnippet(entry: WireEntry): string {
  let snippet = ''
  for (const point of messageText(entry)) {
    if (snippet.length + point.length > 160) break
    snippet += point === '\0' ? '\uFFFD' : point
  }
  return snippet
}
function budget<T>(response: T): T {
  if (Buffer.byteLength(JSON.stringify(response), 'utf8') > NATIVE_HISTORY_RESPONSE_BYTES) return fail()
  return response
}
interface Opened { path: string; handle: FileHandle; stamp: string; directory: boolean }
interface Snapshot {
  entries: FileEntry[]; branch: SessionEntry[]; leafId: string | null; sourceRevision: string
  landmarks?: HistoryLandmark[]
  timings?: ReturnType<typeof sessionTurnTimings>
  tools?: ReturnType<typeof resolveHistoryTools>
}
/** Node-private SDK payload; only the reader's bounded projections enter G1. */
export interface NativeHistorySourceSnapshot {
  sessionId: string
  entries: FileEntry[]
  branch: SessionEntry[]
  leafId: string | null
  sourceRevision: string
}
export type NativeHistorySource = (sessionPath: string) => Promise<NativeHistorySourceSnapshot>

interface HistoryTransfer {
  key: string; id: string; snapshot: Snapshot; fingerprints: string[]
  baseRevision: string | null; prefix: number; next: number
  assertCurrent: () => void
}

interface CachedSnapshot {
  cwd: string; sessionId: string; sessionPath: string; rootIdentity: string; sourceStamp: string; snapshot: Snapshot
}

/** Injected ordinary interactive history uses the original AgentBridge manager.
 * Without injection, retain explicit-root read-only v2/v3 history below.
 * No SDK client, filesystem repair, auth,
 * model, profile writer or environment-derived root. Linux procfs anchors each
 * child open to an already-held parent descriptor, starting at / and rejecting
 * symlinks below the resolved SDK root. Configured root aliases are resolved
 * like ordinary SDK service paths. The first opened root's dev/ino is pinned
 * across requests; a root replacement retires this reader. Concurrent source
 * changes retry a bounded number of read-only attempts without owner retirement.
 * Caller selection checks cancel only that read;
 * connection-owner retirement is explicit. All handles
 * close per request and shutdown waits for that actual work. Unsupported
 * hosts/flags/procfs fail closed, without fallback. This is a software boundary:
 * stamps/dev/ino do not provide OS isolation or defeat inode reuse/mount attacks.
 */
export class NativeHistoryReader {
  private readonly root: string
  private retired = false
  private rootIdentity: string | undefined
  private readonly pending = new Set<Promise<unknown>>()
  private readonly unknownCloses = new Set<FileHandle>()
  // One fully verified source; raw SDK entries stay private to projections.
  // Every request still opens/rechecks/closes the actual source.
  private cachedSnapshot: CachedSnapshot | undefined
  private cachedSource: { key: string; snapshot: Snapshot } | undefined
  private transfer: HistoryTransfer | undefined
  private completedTransfer: HistoryTransfer | undefined
  private transferRequest: object | undefined

  constructor(sdkAgentDir: string, private readonly source?: NativeHistorySource) {
    if (!source && (!text(sdkAgentDir) || !isAbsolute(sdkAgentDir) || resolve(sdkAgentDir) !== sdkAgentDir)) throw new TypeError('Explicit SDK root required')
    this.root = sdkAgentDir
  }

  retire(): void {
    this.retired = true; this.cachedSnapshot = undefined; this.cachedSource = undefined
    this.transfer = undefined; this.completedTransfer = undefined; this.transferRequest = undefined
  }

  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
    if (this.unknownCloses.size) throw new NativeHistoryReadError(true)
  }

  page(params: NativeHistoryPageParams, assertCurrent: () => void,
    images?: { assertSelected: () => void; jpeg?: HistoryJpegEncoder }): Promise<NativeHistoryResponses['session.history.page']> {
    return this.run(async check => {
      const p = parseNativeHistoryParams('session.history.page', JSON.stringify(params))
      if (p.transfer) return this.transferPage(p, check, assertCurrent, images)
      const snapshot = await this.snapshot(p.target, check)
      check()
      if (p.sourceRevision !== null && p.sourceRevision !== snapshot.sourceRevision) {
        return { target: p.target, sourceInvalidated: true as const }
      }
      const total = snapshot.branch.length
      const anchor = p.anchorEntryId === undefined ? undefined
        : snapshot.branch.findIndex(entry => entry.id === p.anchorEntryId)
      if (anchor === -1) return { target: p.target, sourceInvalidated: true as const }
      const end = anchor === undefined ? p.before ?? total : Math.min(total, anchor + p.limit)
      if (end > total) return fail()
      return this.projectRange(snapshot, p, Math.max(0, end - p.limit), end, check, images, undefined, anchor)
    }, assertCurrent)
  }

  private async transferPage(p: NativeHistoryPageParams, check: () => void, assertCurrent: () => void,
    images?: { assertSelected: () => void; jpeg?: HistoryJpegEncoder }): Promise<NativeHistoryPageResponse> {
    const request = p.transfer!
    const key = JSON.stringify([p.target.cwd, p.target.sessionPath, p.target.sessionId, p.target.selectionRevision])
    // Retired selections release only their private transfer state. No timer,
    // row cap, disk rescan or current-source comparison touches a pinned stream.
    for (const state of [this.transfer, this.completedTransfer]) {
      if (!state) continue
      try { state.assertCurrent(); if (state.key !== key) throw new NativeHistoryReadError() }
      catch {
        if (this.transfer === state) this.transfer = undefined
        if (this.completedTransfer === state) this.completedTransfer = undefined
      }
    }
    let state: HistoryTransfer
    if (request.snapshotId === null) {
      const admission = {}
      this.transferRequest = admission
      this.transfer = undefined
      const original = await this.snapshot(p.target, check, true)
      check()
      if (this.transferRequest !== admission) return fail()
      // Snapshotting SDK-owned arrays by reference would let live appends mutate
      // the stream. Clone originals once, before any projection/cache is built.
      const snapshot: Snapshot = JSON.parse(JSON.stringify({ entries: original.entries, branch: original.branch,
        leafId: original.leafId, sourceRevision: original.sourceRevision })) as Snapshot
      const timings = snapshot.timings = sessionTurnTimings(snapshot.branch, true)
      const tools = snapshot.tools = resolveHistoryTools(snapshot.branch, snapshot.branch)
      const fingerprints = historyTransferFingerprints(snapshot.entries, snapshot.branch, timings, tools)
      const previous = this.completedTransfer
      const prefix = previous?.key === key && request.baseRevision === previous.snapshot.sourceRevision
        ? historyTransferPrefix(previous.fingerprints, fingerprints, snapshot.branch) : 0
      state = { key, id: `history-${randomUUID()}`, snapshot, fingerprints, baseRevision: request.baseRevision,
        prefix, next: prefix, assertCurrent: () => { assertCurrent(); images?.assertSelected() } }
      this.transfer = state
    } else {
      const active = this.transfer
      if (!active || active.key !== key || active.id !== request.snapshotId
        || active.next !== request.offset || active.baseRevision !== request.baseRevision
        || active.snapshot.sourceRevision !== p.sourceRevision) return fail()
      state = active
    }
    const offset = state.next
    const response = await this.projectRange(state.snapshot, p, offset,
      Math.min(state.snapshot.branch.length, offset + p.limit), check, images, state)
    check()
    state.assertCurrent()
    if (this.transfer !== state || state.next !== offset) return fail()
    state.next = response.page.end
    if (response.transfer!.done) {
      this.completedTransfer = state
      this.transfer = undefined
    }
    return response
  }

  /** Shared ordinary-page and fixed-snapshot projection. A forward transfer
   * always retains its first physical slot while shrinking its end for G1. */
  private async projectRange(snapshot: Snapshot, p: NativeHistoryPageParams, start: number, end: number,
    check: () => void, images?: { assertSelected: () => void; jpeg?: HistoryJpegEncoder },
    transfer?: HistoryTransfer, anchor?: number): Promise<NativeHistoryPageResponse> {
    const total = snapshot.branch.length
    const timings = snapshot.timings ??= sessionTurnTimings(snapshot.branch, true)
    const tools = snapshot.tools ??= resolveHistoryTools(snapshot.branch, snapshot.branch)
    let omitted = false
    for (;;) {
      check()
      const window = snapshot.branch.slice(start, end)
      const summaries = new Map<object, NonNullable<ReturnType<typeof historyToolSummary>>>()
      const entries = window.map(entry => {
        const row: WireEntry = omitted ? { type: '_pion_omitted', id: entry.id, parentId: entry.parentId, timestamp: entry.timestamp }
          : visible(entry, timings.get(entry.id), true)
        const link = tools.get(entry.id)
        if (row.message?.role === 'toolResult' && link) {
          const summary = historyToolSummary(link, p.target.cwd)
          if (summary) summaries.set(row.message, summary)
        }
        return row
      })
      const response: NativeHistoryPageResponse = { target: p.target, sourceRevision: snapshot.sourceRevision,
        page: { entries, toolResults: [], start, end, total, leafId: snapshot.leafId, mode: 'build' },
        ...(p.liveProbes === undefined ? {} : {
          liveMatches: historyLiveEvidence(snapshot.entries, snapshot.branch, p.target, start, end, p.liveProbes)
        }),
        ...(transfer ? { transfer: { snapshotId: transfer.id, baseRevision: transfer.baseRevision,
          prefix: transfer.prefix, offset: start, next: end, total, done: end === total } } : {}) }
      attachHistoryFileChanges(response, p.target.cwd, tools, entries)
      attachHistoryToolSummaries(response, summaries)
      if (images && !omitted) {
        try {
          await attachHistoryUserImages(response, snapshot.entries, snapshot.branch, window, timings,
            () => { check(); images.assertSelected() }, images.jpeg, tools)
        } catch { check() } // Optional media keeps the original base-page behavior.
      }
      check()
      try {
        // Include transfer metadata, file/tool receipts and derived images in
        // exactly the same clipped envelope that the pipe will serialize.
        budget(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: response }, 'session.history.page'))
        return response
      } catch {
        const length = end - start
        if (!length || (length === 1 && omitted)) return fail()
        if (length === 1) omitted = true
        else if (transfer || (anchor !== undefined && anchor < start + Math.ceil(length / 2))) {
          end = start + Math.ceil(length / 2)
        } else start = end - Math.ceil(length / 2)
      }
    }
  }

  index(params: NativeHistoryIndexParams, assertCurrent: () => void): Promise<NativeHistoryResponses['session.history.index']> {
    return this.run(async check => {
      const p = parseNativeHistoryParams('session.history.index', JSON.stringify(params))
      const snapshot = await this.snapshot(p.target, check)
      check()
      if (p.sourceRevision !== null && p.sourceRevision !== snapshot.sourceRevision) {
        return { target: p.target, sourceInvalidated: true as const }
      }
      const landmarks: HistoryLandmark[] = snapshot.landmarks ?? []
      if (!snapshot.landmarks) snapshot.branch.forEach((entry, entryIndex) => {
        if (entry.type !== 'message' || entry.message.role !== 'user') return
        const projected = visible(entry)
        // Image-only user entries still have real landmarks, with no image data.
        const timestamp: unknown = entry.message.timestamp
        if (timestamp !== undefined && !clock(timestamp)) return fail()
        landmarks.push({ entryId: entry.id, entryIndex, ordinal: landmarks.length + 1,
          snippet: messageSnippet(projected), timestamp: entry.timestamp,
          ...(timestamp === undefined ? {} : { messageTimestamp: timestamp }) })
      })
      snapshot.landmarks = landmarks
      const start = p.cursor ?? 0
      if (start > landmarks.length) return fail()
      let end = Math.min(landmarks.length, start + (p.limit ?? 4096))
      // Each G1 frame is bounded; the complete private index has no count cap.
      // Charge its actual display envelope too (snippets share G1 metadata budgets).
      for (;;) {
        const response = { target: p.target, sourceRevision: snapshot.sourceRevision,
          index: { sessionPath: p.target.sessionPath, leafId: snapshot.leafId,
            totalEntries: snapshot.branch.length, landmarks: landmarks.slice(start, end) },
          indexPage: { start, end, total: landmarks.length } }
        try {
          budget(response)
          budget(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value: response }))
          check()
          return response
        } catch {
          if (end - start <= 1) return fail()
          end = start + Math.floor((end - start) / 2)
        }
      }
    }, assertCurrent)
  }

  /** Explicit Task-page refresh only. Shares the history keeper, FD admission,
   * full selected branch and actual-close/shutdown gates; no runtime restoration. */
  taskDisplay(target: NativeHistoryTarget, assertCurrent: () => void): Promise<NativeP4PersistedTaskDisplay> {
    return this.run(async check => {
      const p = parseNativeHistoryParams('session.history.index', JSON.stringify({ target, sourceRevision: null }))
      const snapshot = await this.snapshot(p.target, check)
      check()
      const tasks = sessionTasks(snapshot.branch, snapshot.leafId)
      check()
      return budget({ status: 'persisted-display' as const, target: p.target,
        sourceRevision: snapshot.sourceRevision, leafId: snapshot.leafId, tasks })
    }, assertCurrent)
  }

  private run<T>(operation: (check: () => void) => Promise<T>, assertCurrent: () => void): Promise<T> {
    const check = (): void => {
      if (this.retired || this.unknownCloses.size) throw new NativeHistoryReadError(this.unknownCloses.size > 0)
      // A retired selection cancels only its read. The shared reader belongs to
      // the connection; root-identity/owner retirement is explicit and sticky.
      assertCurrent()
    }
    try { check(); if (!this.source && this.pending.size) return Promise.reject(new NativeHistoryReadError()) } catch (error) { return Promise.reject(error) }
    // Start after registration: retirement always sees the admitted real work.
    const promise = Promise.resolve().then(() => { check(); return operation(check) }).catch((error: unknown) => {
      // JSON/FS/SDK errors may embed transcript text or private local paths.
      throw error instanceof NativeHistoryReadError ? error : new NativeHistoryReadError()
    })
    this.pending.add(promise)
    void promise.then(() => this.pending.delete(promise), () => this.pending.delete(promise))
    return promise
  }

  private async snapshot(target: NativeHistoryTarget, check: () => void, fresh = false): Promise<Snapshot> {
    if (this.source) {
      const snapshot = await this.source(target.sessionPath)
      check()
      if (snapshot.sessionId !== target.sessionId) return fail()
      const key = JSON.stringify([target.cwd, target.sessionPath, target.sessionId])
      if (!fresh && this.cachedSource?.key === key && this.cachedSource.snapshot.sourceRevision === snapshot.sourceRevision) return this.cachedSource.snapshot
      this.cachedSource = { key, snapshot }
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
    if (process.platform !== 'linux' || !constants.O_NOFOLLOW || !constants.O_DIRECTORY) return fail()
    if (!isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd || !isAbsolute(target.sessionPath)
      || resolve(target.sessionPath) !== target.sessionPath) return fail()
    const bucket = sessionDiscoveryDirectory(target.cwd, this.root)
    if (dirname(target.sessionPath) !== bucket || !basename(target.sessionPath).endsWith('.jsonl')) return fail()
    const root = await realpath(this.root)
    check()
    const resolvedBucket = sessionDiscoveryDirectory(target.cwd, root)
    const ancestors = ['/']
    for (const segment of root.split('/').filter(Boolean)) ancestors.push(join(ancestors.at(-1)!, segment))
    const paths = [...ancestors, join(root, 'sessions'), resolvedBucket, join(resolvedBucket, basename(target.sessionPath))]
    // Creating sessions or runtime metadata changes directory timestamps during
    // normal reads. Pin directory identity/type; only source bytes need a stamp.
    const sourceStamp = (_path: string, stat: BigIntStats): string => stat.isDirectory()
      ? `${stat.dev}:${stat.ino}:${stat.mode}` : stamp(stat)
    const verifyRoot = (path: string, stat: BigIntStats): void => {
      if (path === root && this.rootIdentity !== undefined
        && (this.rootIdentity !== `${stat.dev}:${stat.ino}` || !stat.isDirectory())) {
        this.retire()
        return fail()
      }
    }
    const opened: Opened[] = []
    let bytes: Buffer | undefined
    let cached: CachedSnapshot | undefined
    let verifiedStamp: string | undefined
    try {
      for (const [index, path] of paths.entries()) {
        check()
        const parent = opened.at(-1)
        const anchored = parent ? `/proc/self/fd/${parent.handle.fd}/${basename(path)}` : '/'
        const named = await lstat(anchored, { bigint: true })
        check()
        verifyRoot(path, named)
        const directory = index < paths.length - 1
        if (directory ? !named.isDirectory() : !named.isFile()) return fail()
        const handle = await open(anchored, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK | (directory ? constants.O_DIRECTORY : 0))
        const source: Opened = { path, handle, stamp: sourceStamp(path, named), directory }
        opened.push(source) // retain before any owner/stat failure
        check()
        const actual = await handle.stat({ bigint: true })
        verifyRoot(path, actual)
        if (path === root && actual.isDirectory()) this.rootIdentity ??= `${actual.dev}:${actual.ino}`
        check()
        if (directory ? !actual.isDirectory() : !actual.isFile()) return fail()
        if (sourceStamp(path, actual) !== source.stamp) {
          if (!directory) throw new HistorySourceChanged()
          return fail()
        }
      }
      const source = opened.at(-1)!
      const size = (await source.handle.stat({ bigint: true })).size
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
          const { bytesRead } = await source.handle.read(chunk, 0, chunk.length, null)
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
      for (const source of opened) {
        check()
        const actual = await source.handle.stat({ bigint: true })
        const named = await lstat(source.path, { bigint: true })
        verifyRoot(source.path, actual)
        verifyRoot(source.path, named)
        check()
        if (!source.directory && (sourceStamp(source.path, actual) !== source.stamp || sourceStamp(source.path, named) !== source.stamp)) {
          throw new HistorySourceChanged()
        }
        if (sourceStamp(source.path, actual) !== source.stamp || sourceStamp(source.path, named) !== source.stamp
          || (source.directory ? !actual.isDirectory() || !named.isDirectory() : !actual.isFile() || !named.isFile())) return fail()
      }
      if (await realpath(this.root) !== root) { this.retire(); return fail() }
      check()
    } catch (error) {
      this.cachedSnapshot = undefined
      throw error
    } finally {
      // Close all admitted handles even if an earlier close fails. Never retry an
      // unknown close or discard that handle, and never report clean shutdown.
      for (const source of opened.reverse()) {
        try { await source.handle.close() } catch { this.unknownCloses.add(source.handle) }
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
