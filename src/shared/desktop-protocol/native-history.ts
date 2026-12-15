import { parseDesktopJson } from './handshake'
import type { SessionEntriesPage, SessionHistoryIndex } from '../types'

/** Internal Agent pipe schema; the original Bridge/SDK or explicit read-only adapter owns the source. */
export const NATIVE_HISTORY_METHODS = ['session.history.page', 'session.history.index'] as const
export type NativeHistoryMethod = typeof NATIVE_HISTORY_METHODS[number]

export interface NativeHistoryTarget {
  cwd: string
  sessionPath: string
  sessionId: string
  /** Positive UI selection generation, independent of SDK identity/revisions. */
  selectionRevision: number
}

export interface NativeHistoryPageParams {
  target: NativeHistoryTarget
  before: number | null
  /** Null packs a complete-transfer chunk by framed bytes, without a row ceiling. */
  limit: number | null
  sourceRevision: string | null
  /** Selected SDK window. Explicit physical ranges keep their anchors across G1 chunks. */
  windowed?: true
  /** On reselect, confirm the mounted SDK window or resolve its anchor on the new branch. */
  cachedRevision?: string
  /** Keys of admitted display rows held by this browser. */
  windowKeys?: string[]
  /** Cheap tail before the same window's ancestry-dependent receipts. */
  windowPreview?: true
  /** Single selected result disclosure, pinned to the page source. */
  toolResult?: string
  /** First current-context preview; only valid on a fresh complete-transfer root. */
  context?: true
  liveProbes?: string[]
  /** Locate this exact selected-branch entry in a fresh source, without old coordinates. */
  anchorEntryId?: string
  /** Manual reading: keep the last visible SDK row across intervening tool entries. */
  throughEntryId?: string
  /** Following a live tail: include the first visible row if it is still on this branch. */
  tailFromEntryId?: string
  /** Fixed Node-private snapshot, streamed through the existing page method. */
  transfer?: { snapshotId: string | null; offset: number; baseRevision: string | null }
}

export interface NativeHistoryIndexParams {
  target: NativeHistoryTarget
  sourceRevision: string | null
  /** Read only landmarks for the selected window's source revision. */
  windowed?: true
  /** Read the active page transfer's frozen branch. Requires its source revision. */
  snapshotId?: string
  /** Private landmark offset; continuation requires the accepted source revision. */
  cursor?: number
  limit?: number
}

export interface NativeHistoryParameters {
  'session.history.page': NativeHistoryPageParams
  'session.history.index': NativeHistoryIndexParams
}

/** The explicit-root reader derives opaque receipts from verified source bytes and leaf.
 * This schema conveys no filesystem authority or SDK identity/clock generation.
 */
export interface NativeHistoryPageResponse {
  target: NativeHistoryTarget
  sourceRevision: string
  /** Message timestamps are the SDK message clock, separate from entry.timestamp.
   * User-only message._pionTurnTiming is validated against the complete selected
   * ancestry, even when its custom receipt lies beyond this page. Explicit null
   * retires ending evidence for that SDK user; omission leaves it unknown.
   * Timing fields never authorize execution or billing. At G1 serialization,
   * verified toolResult rows may carry `_pionFileChange` (NativeCapturedFileChange).
   * The private Agent pipe may also serialize `_pionUserImages` (NativeUserImages)
   * on verified, currently selected user rows. It never carries original bytes.
   * Ordinary toolCall parts can include `_pionToolInput` (NativeToolInput).
   * Verified ordinary toolResult messages may also carry exact `toolName` and
   * `_pionToolSummary` (NativeToolSummary). On disclosure or full transfer the
   * verified text travels in `_pionToolOutput`, outside the empty content shell.
   * Selected toolResult rows may carry `_pionToolImages` (NativeToolImages)
   * outside that shell, sharing the derived-image budget with user rows.
   */
  page: SessionEntriesPage
  /** Physical order. Only misses occur in page.entries; null always carries a row. */
  rowKeys?: (string | null)[]
  windowPreview?: true
  /** Display-only Pi context preview; complete branch offsets remain in transfer. */
  context?: true
  liveMatches?: Array<{ entryId: string; position: number | null; inputId?: string }>
  transfer?: {
    snapshotId: string; baseRevision: string | null; prefix: number
    offset: number; next: number; total: number; done: boolean
  }
}

export interface NativeHistoryIndexResponse {
  target: NativeHistoryTarget
  sourceRevision: string
  index: SessionHistoryIndex
  /** Offsets into the complete ordered landmark list, independent of entryIndex. */
  indexPage: { start: number; end: number; total: number }
}

/** A verified current source supersedes the requested revision, or a fresh
 * anchor is absent from its selected branch. Keep the accepted display; an
 * anchor request already uses a fresh source and must not refresh repeatedly. */
export interface NativeHistorySourceInvalidated {
  target: NativeHistoryTarget
  sourceInvalidated: true
}

export interface NativeHistoryWindowReceipt {
  target: NativeHistoryTarget
  sourceRevision: string
  retainedWindow: { total: number; leafId: string | null }
  liveMatches?: NativeHistoryPageResponse['liveMatches']
}

export interface NativeHistoryResponses {
  'session.history.page': NativeHistoryPageResponse | NativeHistorySourceInvalidated | NativeHistoryWindowReceipt
  'session.history.index': NativeHistoryIndexResponse | NativeHistorySourceInvalidated
}

const fields = (value: unknown, keys: readonly string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && keys.every(key => Object.hasOwn(value, key))
const text = (value: unknown): value is string =>
  typeof value === 'string' && value.length > 0 && !value.includes('\0')
const unsigned = (value: unknown): value is number =>
  typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
const target = (value: unknown): value is NativeHistoryTarget =>
  fields(value, ['cwd', 'sessionPath', 'sessionId', 'selectionRevision'])
  && text(value.cwd) && text(value.sessionPath) && text(value.sessionId)
  && unsigned(value.selectionRevision) && value.selectionRevision > 0
const sourceRevision = (value: unknown): value is string | null => value === null || text(value)
const snapshotId = (value: unknown): value is string =>
  text(value) && /^history-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value)

/** Parse primitive raw JSON parameters, preserving duplicate/numeric-token checks.
 * Shape validation conveys no ownership, filesystem access or snapshot authority.
 */
export function parseNativeHistoryParams<M extends NativeHistoryMethod>(method: M, input: unknown): NativeHistoryParameters[M] {
  // G1 already bounds the complete UTF-8 frame. Keep legal escaped paths and
  // live probes inside that same transport budget, without a second smaller cap.
  const parsed = parseDesktopJson(input, 1024 * 1024)
  return validateNativeHistoryParams(method, parsed.ok ? parsed.value : undefined)
}

export function validateNativeHistoryParams<M extends NativeHistoryMethod>(method: M, p: unknown): NativeHistoryParameters[M] {
  const page = method === 'session.history.page'
  if ((!page && method !== 'session.history.index')
    || !fields(p, page ? ['target', 'before', 'limit', 'sourceRevision'] : ['target', 'sourceRevision'])
    || !target(p.target) || !sourceRevision(p.sourceRevision)
    || (page && !((p.before === null || unsigned(p.before)) && (p.limit === null
      ? p.transfer !== undefined : unsigned(p.limit) && p.limit >= 1)))) {
    throw new Error('Invalid native history parameters')
  }
  if (!page && ((p.cursor !== undefined && (!unsigned(p.cursor) || (p.cursor > 0 && p.sourceRevision === null)))
    || (p.limit !== undefined && (!unsigned(p.limit) || p.limit < 1)))) {
    throw new Error('Invalid native history index cursor')
  }
  if (p.windowed !== undefined && (p.windowed !== true || p.transfer !== undefined || p.snapshotId !== undefined)) {
    throw new Error('Invalid native history window')
  }
  if ((p.cachedRevision !== undefined || p.windowKeys !== undefined || p.windowPreview !== undefined || p.toolResult !== undefined
    || p.tailFromEntryId !== undefined || p.throughEntryId !== undefined)
    && (!page || !p.windowed
      || (p.cachedRevision !== undefined && (!text(p.cachedRevision) || p.sourceRevision !== null
        || p.before !== null || p.windowPreview !== undefined))
      || (p.throughEntryId !== undefined && (!text(p.throughEntryId) || p.anchorEntryId === undefined))
      || (p.windowKeys !== undefined && (!Array.isArray(p.windowKeys) || !p.windowKeys.every(text)))
      || (p.tailFromEntryId !== undefined && (!text(p.tailFromEntryId) || p.before !== null || p.sourceRevision !== null
        || p.anchorEntryId !== undefined || p.windowPreview !== undefined))
      || (p.windowPreview !== undefined && (p.windowPreview !== true || p.before !== null
        || p.anchorEntryId !== undefined || p.sourceRevision !== null))
      || (p.toolResult !== undefined && (!text(p.toolResult) || !p.sourceRevision || p.limit !== 1
        || p.before !== null || p.windowKeys !== undefined)))) {
    throw new Error('Invalid native window projection')
  }
  if (p.snapshotId !== undefined && (!snapshotId(p.snapshotId) || p.sourceRevision === null)) {
    throw new Error('Invalid native history index snapshot')
  }
  if (p.anchorEntryId !== undefined
    && !(text(p.anchorEntryId) && p.sourceRevision === null && p.before === null)) {
    throw new Error('Invalid native history anchor')
  }
  if (p.transfer !== undefined) {
    const t = p.transfer
    if (!page || !fields(t, ['snapshotId', 'offset', 'baseRevision'])
      || !(t.snapshotId === null || snapshotId(t.snapshotId))
      || !unsigned(t.offset) || !sourceRevision(t.baseRevision) || p.before !== null
      || p.anchorEntryId !== undefined
      || (t.snapshotId === null ? t.offset !== 0 || p.sourceRevision !== null : p.sourceRevision === null)) {
      throw new Error('Invalid native history transfer')
    }
  }
  if (p.context !== undefined && (!page || p.context !== true
    || p.transfer === undefined || (p.transfer as { snapshotId?: unknown }).snapshotId !== null)) {
    throw new Error('Invalid native history context preview')
  }
  if (p.liveProbes !== undefined) {
    const probes = p.liveProbes
    if (!Array.isArray(probes) || new Set(probes).size !== probes.length
      || !probes.every(item => typeof item === 'string' && (item.startsWith('sdk:')
        ? text(item.slice(4)) : item.startsWith('input:') && text(item.slice(6))))) {
      throw new Error('Invalid native history live probes')
    }
  }
  const { cwd, sessionPath, sessionId, selectionRevision } = p.target
  const result: Record<string, unknown> = { target: { cwd, sessionPath, sessionId, selectionRevision }, sourceRevision: p.sourceRevision }
  if (p.windowed) result.windowed = true
  const keys = page ? ['before', 'limit', 'context', 'liveProbes', 'anchorEntryId', 'throughEntryId', 'tailFromEntryId', 'cachedRevision', 'windowPreview', 'windowKeys', 'toolResult'] : ['cursor', 'limit', 'snapshotId']
  for (const key of keys) if (p[key] !== undefined) result[key] = p[key]
  if (p.transfer !== undefined) {
    const { snapshotId, offset, baseRevision } = p.transfer as NonNullable<NativeHistoryPageParams['transfer']>
    result.transfer = { snapshotId, offset, baseRevision }
  }
  return result as unknown as NativeHistoryParameters[M]
}
