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
  /** First current-context preview; only valid on a fresh complete-transfer root. */
  context?: true
  liveProbes?: string[]
  /** Locate this exact selected-branch entry in a fresh source, without old coordinates. */
  anchorEntryId?: string
  /** Fixed Node-private snapshot, streamed through the existing page method. */
  transfer?: { snapshotId: string | null; offset: number; baseRevision: string | null }
}

export interface NativeHistoryIndexParams {
  target: NativeHistoryTarget
  sourceRevision: string | null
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
   * Verified ordinary toolResult messages may also carry exact `toolName` and
   * `_pionToolSummary` (NativeToolSummary). Their content shell carries no output.
   * Selected toolResult rows may carry `_pionToolImages` (NativeToolImages)
   * outside that shell, sharing the derived-image budget with user rows.
   */
  page: SessionEntriesPage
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

export interface NativeHistoryResponses {
  'session.history.page': NativeHistoryPageResponse | NativeHistorySourceInvalidated
  'session.history.index': NativeHistoryIndexResponse | NativeHistorySourceInvalidated
}

const fields = (value: unknown, keys: readonly string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key))
const text = (value: unknown, max: number): value is string =>
  typeof value === 'string' && value.length > 0 && value.length <= max && !value.includes('\0')
const unsigned = (value: unknown): value is number =>
  typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
const target = (value: unknown): value is NativeHistoryTarget =>
  fields(value, ['cwd', 'sessionPath', 'sessionId', 'selectionRevision'])
  && text(value.cwd, 4096) && text(value.sessionPath, 4096) && text(value.sessionId, 512)
  && unsigned(value.selectionRevision) && value.selectionRevision > 0
const sourceRevision = (value: unknown): value is string | null => value === null || text(value, 512)
const snapshotId = (value: unknown): value is string =>
  text(value, 128) && /^history-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value)

/** Parse primitive raw JSON parameters, preserving duplicate/numeric-token checks.
 * Shape validation conveys no ownership, filesystem access or snapshot authority.
 */
export function parseNativeHistoryParams<M extends NativeHistoryMethod>(method: M, input: unknown): NativeHistoryParameters[M] {
  // G1 already bounds the complete UTF-8 frame. Keep legal escaped paths and
  // live probes inside that same transport budget, without a second smaller cap.
  const parsed = parseDesktopJson(input, 1024 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  const page = method === 'session.history.page'
  if ((!page && method !== 'session.history.index')
    || !fields(p, page ? ['target', 'before', 'limit', 'sourceRevision',
      ...(['liveProbes', 'anchorEntryId', 'transfer', 'context'].filter(key => p && typeof p === 'object' && Object.hasOwn(p, key)))]
      : ['target', 'sourceRevision',
        ...(['cursor', 'limit', 'snapshotId'].filter(key => p && typeof p === 'object' && Object.hasOwn(p, key)))])
    || !target(p.target) || !sourceRevision(p.sourceRevision)
    || (page && !((p.before === null || unsigned(p.before)) && (p.limit === null
      ? Object.hasOwn(p, 'transfer') : unsigned(p.limit) && p.limit >= 1 && p.limit <= 200)))) {
    throw new Error('Invalid native history parameters')
  }
  if (!page && ((Object.hasOwn(p, 'cursor') && (!unsigned(p.cursor) || (p.cursor > 0 && p.sourceRevision === null)))
    || (Object.hasOwn(p, 'limit') && (!unsigned(p.limit) || p.limit < 1 || p.limit > 4096)))) {
    throw new Error('Invalid native history index cursor')
  }
  if (Object.hasOwn(p, 'snapshotId') && (!snapshotId(p.snapshotId) || p.sourceRevision === null)) {
    throw new Error('Invalid native history index snapshot')
  }
  if (Object.hasOwn(p, 'anchorEntryId')
    && !(text(p.anchorEntryId, 512) && p.sourceRevision === null && p.before === null)) {
    throw new Error('Invalid native history anchor')
  }
  if (Object.hasOwn(p, 'transfer')) {
    const t = p.transfer
    if (!page || !fields(t, ['snapshotId', 'offset', 'baseRevision'])
      || !(t.snapshotId === null || snapshotId(t.snapshotId))
      || !unsigned(t.offset) || !sourceRevision(t.baseRevision) || p.before !== null
      || Object.hasOwn(p, 'anchorEntryId')
      || (t.snapshotId === null ? t.offset !== 0 || p.sourceRevision !== null : p.sourceRevision === null)) {
      throw new Error('Invalid native history transfer')
    }
  }
  if (Object.hasOwn(p, 'context') && (!page || p.context !== true
    || !Object.hasOwn(p, 'transfer') || (p.transfer as { snapshotId?: unknown }).snapshotId !== null)) {
    throw new Error('Invalid native history context preview')
  }
  if (Object.hasOwn(p, 'liveProbes')) {
    const probes = p.liveProbes
    if (!Array.isArray(probes) || probes.length > 256 || new Set(probes).size !== probes.length
      || new TextEncoder().encode(JSON.stringify(probes)).length > 30_002
      || !probes.every(item => typeof item === 'string' && (item.startsWith('sdk:')
        ? text(item.slice(4), 512) : item.startsWith('input:') && text(item.slice(6), 512)))) {
      throw new Error('Invalid native history live probes')
    }
  }
  return p as unknown as NativeHistoryParameters[M]
}
