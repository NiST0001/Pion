import { createHash } from 'node:crypto'
import { constants, type BigIntStats } from 'node:fs'
import { lstat, open, type FileHandle } from 'node:fs/promises'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import { sessionDiscoveryDirectory } from '../../../main/agent/session-discovery'
import { sessionTasks, sessionTurnTimings } from '../../../main/agent/wire'
import type { NativeP4PersistedTaskDisplay } from '../../../shared/desktop-protocol/native-p4-tasks'
import type { TurnTiming } from '../../../shared/conversation-timing'
import { stripComputerUseAgentImages } from '../../../shared/computer-use-agent'
import { parseNativeHistoryParams } from '../../../shared/desktop-protocol/native-history'
import { historyLiveEvidence } from './history-live-evidence'
import { assistantErrorKind, historyAssistantErrors } from './assistant-error'
import { attachHistoryUserImages, type HistoryJpegEncoder } from './history-user-images'
import { attachHistoryFileChanges, resolveHistoryTools } from './history-file-changes'
import { attachHistoryToolSummaries, historyToolSummary } from './tool-summary'
import type {
  NativeHistoryIndexParams, NativeHistoryIndexResponse, NativeHistoryPageParams,
  NativeHistoryPageResponse, NativeHistoryTarget
} from '../../../shared/desktop-protocol/native-history'
import type { HistoryLandmark, WireContentPart, WireEntry, WireMessage, WireTextPart } from '../../../shared/types'
import { captureSnapshotThinkingSummary } from '../../../shared/responses-display-summary'

export type { NativeHistoryPageParams, NativeHistoryPageResponse, NativeHistoryIndexParams, NativeHistoryIndexResponse }

// Reserve envelope space within the existing 1 MiB Agent pipe frame. A smaller
// negotiated transport must apply its own final envelope check as well.
export const NATIVE_HISTORY_RESPONSE_BYTES = 1024 * 1024 - 16 * 1024
// UI-history intake only; independent of the unbounded long-term usage ledger.
// Exceeding any limit rejects the whole snapshot, preserving the source.
export const NATIVE_HISTORY_LIMITS = Object.freeze({
  sourceBytes: 64 * 1024 * 1024, lineBytes: 8 * 1024 * 1024,
  entries: 100_000, lineNodes: 100_000, nodes: 1_000_000, depth: 128
})
export class NativeHistoryReadError extends Error {
  constructor(readonly closeUnknown = false) { super('Native history unavailable') }
}
const fail = (): never => { throw new NativeHistoryReadError() }
const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const text = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && !v.includes('\0')
const identity = (v: unknown): v is string => text(v) && v.length <= 512
const clock = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v) && Number.isFinite(new Date(v).getTime())
const stamp = (s: BigIntStats): string => [s.dev, s.ino, s.mode, s.size, s.mtimeNs, s.ctimeNs].join(':')

/** JSON grammar with duplicate decoded-key rejection, including nested opaque
 * SDK data. Ordinary JSON floating-point numbers are retained; the wire request
 * parser's integer-token restriction intentionally stays outside this parser. */
function sdkJson(raw: string, total: { nodes: number }): unknown {
  let pos = 0
  let nodes = 0
  const consume = (): void => {
    if (++nodes > NATIVE_HISTORY_LIMITS.lineNodes || ++total.nodes > NATIVE_HISTORY_LIMITS.nodes) return fail()
  }
  const primitive = /(?:true|false|null|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?)/y
  const whitespace = (): void => { while (/[\x20\t\r\n]/.test(raw[pos] ?? '') && pos < raw.length) pos++ }
  const string = (): string => {
    const start = pos++
    while (pos < raw.length) {
      const char = raw[pos++]!
      if (char === '"') return JSON.parse(raw.slice(start, pos)) as string
      if (char === '\\') pos++
    }
    return fail()
  }
  const value = (depth: number): unknown => {
    if (depth > NATIVE_HISTORY_LIMITS.depth) return fail()
    consume()
    whitespace()
    const char = raw[pos]
    if (char === '"') return string()
    if (char === '{' || char === '[') {
      pos++
      const object = char === '{'
      const keys = new Set<string>()
      const result: Record<string, unknown> = Object.create(null)
      const array: unknown[] = []
      whitespace()
      if (raw[pos] === (object ? '}' : ']')) { pos++; return object ? result : array }
      while (true) {
        whitespace()
        if (object) {
          if (raw[pos] !== '"') return fail()
          consume() // decoded object keys also allocate memory
          const key = string()
          if (keys.has(key)) return fail()
          keys.add(key)
          whitespace()
          if (raw[pos++] !== ':') return fail()
          result[key] = value(depth + 1)
        } else array.push(value(depth + 1))
        whitespace()
        const delimiter = raw[pos++]
        if (delimiter === (object ? '}' : ']')) return object ? result : array
        if (delimiter !== ',') return fail()
      }
    }
    primitive.lastIndex = pos
    const token = primitive.exec(raw)?.[0]
    if (!token) return fail()
    pos += token.length
    const parsed: unknown = JSON.parse(token)
    if (typeof parsed === 'number' && !Number.isFinite(parsed)) return fail()
    return parsed
  }
  const result = value(0)
  whitespace()
  if (pos !== raw.length) return fail()
  return result
}

function verifiedEntries(bytes: Buffer, target: NativeHistoryTarget): FileEntry[] {
  const raw = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes)
  const entries: Record<string, unknown>[] = []
  const ids = new Set<string>()
  const total = { nodes: 0 }
  let offset = 0
  while (offset < raw.length) {
    const newline = raw.indexOf('\n', offset)
    const end = newline < 0 ? raw.length : newline
    const line = raw.slice(offset, end)
    offset = end + 1
    if (Buffer.byteLength(line, 'utf8') > NATIVE_HISTORY_LIMITS.lineBytes) return fail()
    if (!line.trim()) continue
    if (entries.length > NATIVE_HISTORY_LIMITS.entries) return fail()
    const entry = sdkJson(line, total)
    if (!record(entry) || !text(entry.type)) return fail()
    if (!entries.length) {
      if (entry.type !== 'session' || entry.version !== 3 || entry.cwd !== target.cwd || !identity(entry.id) || entry.id !== target.sessionId
        || !text(entry.timestamp) || !Number.isFinite(Date.parse(entry.timestamp))) return fail()
    } else {
      if (entry.type === 'session' || !identity(entry.id) || ids.has(entry.id)
        || !(entry.parentId === null || (identity(entry.parentId) && ids.has(entry.parentId)))
        || !text(entry.timestamp) || !Number.isFinite(Date.parse(entry.timestamp))) return fail()
      // Parents must already exist in append-only v3. This also excludes cycles,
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
  timings?: ReturnType<typeof sessionTurnTimings>
  tools?: ReturnType<typeof resolveHistoryTools>
}
interface CachedSnapshot {
  cwd: string; sessionId: string; sessionPath: string; rootIdentity: string; sourceStamp: string; snapshot: Snapshot
}

/** Explicit-root read-only v3 history. No SDK client, filesystem repair, auth,
 * model, profile writer or environment-derived root. Linux procfs anchors each
 * child open to an already-held parent descriptor, starting at / and rejecting
 * symlinks in every root ancestor. The first opened root's dev/ino is pinned
 * across requests; a replacement or failed final source recheck permanently
 * retires this reader. Caller selection checks cancel only that read;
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

  constructor(sdkAgentDir: string) {
    if (!text(sdkAgentDir) || !isAbsolute(sdkAgentDir) || resolve(sdkAgentDir) !== sdkAgentDir) throw new TypeError('Explicit SDK root required')
    this.root = sdkAgentDir
  }

  retire(): void { this.retired = true; this.cachedSnapshot = undefined }

  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
    if (this.unknownCloses.size) throw new NativeHistoryReadError(true)
  }

  page(params: NativeHistoryPageParams, assertCurrent: () => void,
    images?: { assertSelected: () => void; jpeg?: HistoryJpegEncoder }): Promise<NativeHistoryPageResponse> {
    return this.run(async check => {
      const p = parseNativeHistoryParams('session.history.page', JSON.stringify(params))
      const snapshot = await this.snapshot(p.target, p.sourceRevision, check)
      check()
      const total = snapshot.branch.length
      const end = p.before ?? total
      if (end > total) return fail()
      const start = Math.max(0, end - p.limit)
      // Reuse the full selected-ancestry receipt validator, including version,
      // unique entry/input identity and exact SDK user clock checks. Page bounds
      // never truncate receipt lookup; abandoned branches remain excluded.
      const timings = snapshot.timings ??= sessionTurnTimings(snapshot.branch, true)
      const window = snapshot.branch.slice(start, end)
      // Validate duplicate IDs and ancestry once for the exact immutable branch.
      // Projection and optional previews below still consume only this page's IDs.
      const tools = snapshot.tools ??= resolveHistoryTools(snapshot.branch, snapshot.branch)
      const summaries = new Map<object, NonNullable<ReturnType<typeof historyToolSummary>>>()
      const entries = window.map(entry => {
        const row = visible(entry, timings.get(entry.id), true)
        const link = tools.get(entry.id)
        if (row.message?.role === 'toolResult' && link) {
          const summary = historyToolSummary(link, p.target.cwd)
          if (summary) summaries.set(row.message, summary)
        }
        return row
      })
      // mode is a compatibility display default, with no execution authority.
      const response: NativeHistoryPageResponse = { target: p.target, sourceRevision: snapshot.sourceRevision,
        page: { entries, toolResults: [], start, end, total, leafId: snapshot.leafId, mode: 'build' },
        ...(p.liveProbes === undefined ? {} : {
          liveMatches: historyLiveEvidence(snapshot.entries, snapshot.branch, p.target, start, end, p.liveProbes)
        }) }
      budget(response)
      attachHistoryFileChanges(response, p.target.cwd, tools, entries)
      attachHistoryToolSummaries(response, summaries)
      if (images) {
        try {
          await attachHistoryUserImages(response, snapshot.entries, snapshot.branch, window, timings,
            () => { check(); images.assertSelected() }, images.jpeg, tools)
        } catch { check() } // Optional media, including retired selection, leaves the base page intact.
      }
      check()
      return response
    }, assertCurrent)
  }

  index(params: NativeHistoryIndexParams, assertCurrent: () => void): Promise<NativeHistoryIndexResponse> {
    return this.run(async check => {
      const p = parseNativeHistoryParams('session.history.index', JSON.stringify(params))
      const snapshot = await this.snapshot(p.target, p.sourceRevision, check)
      check()
      const landmarks: HistoryLandmark[] = []
      snapshot.branch.forEach((entry, entryIndex) => {
        if (entry.type !== 'message' || entry.message.role !== 'user') return
        const projected = visible(entry)
        // Image-only user entries still have real landmarks, with no image data.
        const timestamp: unknown = entry.message.timestamp
        if (timestamp !== undefined && !clock(timestamp)) return fail()
        landmarks.push({ entryId: entry.id, entryIndex, ordinal: landmarks.length + 1,
          snippet: messageSnippet(projected), timestamp: entry.timestamp,
          ...(timestamp === undefined ? {} : { messageTimestamp: timestamp }) })
      })
      check()
      return budget({ target: p.target, sourceRevision: snapshot.sourceRevision,
        index: { sessionPath: p.target.sessionPath, leafId: snapshot.leafId, totalEntries: snapshot.branch.length, landmarks } })
    }, assertCurrent)
  }

  /** Explicit Task-page refresh only. Shares the history keeper, FD admission,
   * full selected branch and actual-close/shutdown gates; no runtime restoration. */
  taskDisplay(target: NativeHistoryTarget, assertCurrent: () => void): Promise<NativeP4PersistedTaskDisplay> {
    return this.run(async check => {
      const p = parseNativeHistoryParams('session.history.index', JSON.stringify({ target, sourceRevision: null }))
      const snapshot = await this.snapshot(p.target, null, check)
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
    try { check(); if (this.pending.size) return Promise.reject(new NativeHistoryReadError()) } catch (error) { return Promise.reject(error) }
    // Start after registration: retirement always sees the admitted real work.
    const promise = Promise.resolve().then(() => { check(); return operation(check) }).catch((error: unknown) => {
      // JSON/FS/SDK errors may embed transcript text or private local paths.
      throw error instanceof NativeHistoryReadError ? error : new NativeHistoryReadError()
    })
    this.pending.add(promise)
    void promise.then(() => this.pending.delete(promise), () => this.pending.delete(promise))
    return promise
  }

  private async snapshot(target: NativeHistoryTarget, expectedRevision: string | null, check: () => void): Promise<Snapshot> {
    if (process.platform !== 'linux' || !constants.O_NOFOLLOW || !constants.O_DIRECTORY) return fail()
    if (!isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd || !isAbsolute(target.sessionPath)
      || resolve(target.sessionPath) !== target.sessionPath) return fail()
    const bucket = sessionDiscoveryDirectory(target.cwd, this.root)
    if (dirname(target.sessionPath) !== bucket || !basename(target.sessionPath).endsWith('.jsonl')) return fail()
    const ancestors = ['/']
    for (const segment of this.root.split('/').filter(Boolean)) ancestors.push(join(ancestors.at(-1)!, segment))
    const paths = [...ancestors, join(this.root, 'sessions'), bucket, target.sessionPath]
    // Unrelated siblings may change ancestor directory timestamps (e.g. /tmp).
    // Their identity/type must stay fixed; source/root retain full stamps.
    const sourceStamp = (path: string, stat: BigIntStats): string => path !== this.root && ancestors.includes(path)
      ? `${stat.dev}:${stat.ino}:${stat.mode}` : stamp(stat)
    const verifyRoot = (path: string, stat: BigIntStats): void => {
      if (path === this.root && this.rootIdentity !== undefined
        && (this.rootIdentity !== `${stat.dev}:${stat.ino}` || !stat.isDirectory())) {
        this.retire()
        return fail()
      }
    }
    const opened: Opened[] = []
    let bytes: Buffer | undefined
    let cached: CachedSnapshot | undefined
    let verifiedStamp: string | undefined
    let rootVerified = false
    let rootOpened = false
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
        if (path === this.root) rootOpened = true
        else check()
        const actual = await handle.stat({ bigint: true })
        verifyRoot(path, actual)
        if (path === this.root && actual.isDirectory()) this.rootIdentity ??= `${actual.dev}:${actual.ino}`
        check()
        if (sourceStamp(path, actual) !== source.stamp || (directory ? !actual.isDirectory() : !actual.isFile())) return fail()
        if (path === this.root) rootVerified = true
      }
      const source = opened.at(-1)!
      const size = (await source.handle.stat({ bigint: true })).size
      check()
      if (size <= 0n || size > BigInt(NATIVE_HISTORY_LIMITS.sourceBytes)) return fail()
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
          if (count > BigInt(NATIVE_HISTORY_LIMITS.sourceBytes) || count > size) return fail()
          chunks.push(chunk.subarray(0, bytesRead))
        }
        if (count !== size || count === 0n || count > BigInt(Number.MAX_SAFE_INTEGER)) return fail()
        bytes = Buffer.concat(chunks)
      }
      // Revoke verification for the entire final pass, including ancestors
      // before the root. Any source failure here permanently isolates the reader.
      rootVerified = false
      for (const source of opened) {
        check()
        const actual = await source.handle.stat({ bigint: true })
        const named = await lstat(source.path, { bigint: true })
        verifyRoot(source.path, actual)
        verifyRoot(source.path, named)
        check()
        if (sourceStamp(source.path, actual) !== source.stamp || sourceStamp(source.path, named) !== source.stamp
          || (source.directory ? !actual.isDirectory() || !named.isDirectory() : !actual.isFile() || !named.isFile())) return fail()
      }
      rootVerified = true
    } catch (error) {
      this.cachedSnapshot = undefined
      // A pinned/opened root with incomplete verification stays isolated even
      // after restoration, including any failure in the final whole-source pass.
      if ((this.rootIdentity !== undefined || rootOpened) && !rootVerified) this.retire()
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
    if (cached) {
      if (expectedRevision !== null && cached.snapshot.sourceRevision !== expectedRevision) return fail()
      return cached.snapshot
    }
    if (!bytes || !verifiedStamp || !this.rootIdentity) return fail()
    const entries = verifiedEntries(bytes, target)
    const { SessionManager } = await import('@earendil-works/pi-coding-agent')
    check()
    // SDK session-manager: inMemory passes persist=false and these entries to
    // _loadEntries; v3 migration is a no-op. _buildIndex retains each real id,
    // chooses the last physical entry as leaf, and getBranch walks parentId.
    const manager = SessionManager.inMemory(target.cwd, undefined, entries)
    const leafId = manager.getLeafId()
    const branch = manager.getBranch()
    const sourceRevision = `nh1:${createHash('sha256').update(bytes).update('\0').update(JSON.stringify(leafId)).digest('hex')}`
    check()
    const snapshot = { entries, branch, leafId, sourceRevision }
    this.cachedSnapshot = { cwd: target.cwd, sessionId: target.sessionId, sessionPath: target.sessionPath,
      rootIdentity: this.rootIdentity, sourceStamp: verifiedStamp, snapshot }
    if (expectedRevision !== null && sourceRevision !== expectedRevision) return fail()
    return snapshot
  }
}
