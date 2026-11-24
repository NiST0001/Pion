import { parseDesktopJson } from './handshake'
import type { SessionEntriesPage, SessionHistoryIndex } from '../types'

/** Internal Agent pipe history schema; the explicit-root reader owns source validation. */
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
  limit: number
  sourceRevision: string | null
  liveProbes?: string[]
}

export interface NativeHistoryIndexParams {
  target: NativeHistoryTarget
  sourceRevision: string | null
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
  liveMatches?: Array<{ entryId: string; position: number | null; inputId?: string }>
}

export interface NativeHistoryIndexResponse {
  target: NativeHistoryTarget
  sourceRevision: string
  index: SessionHistoryIndex
}

export interface NativeHistoryResponses {
  'session.history.page': NativeHistoryPageResponse
  'session.history.index': NativeHistoryIndexResponse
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

/** Parse primitive raw JSON parameters, preserving duplicate/numeric-token checks.
 * Shape validation conveys no ownership, filesystem access or snapshot authority.
 */
export function parseNativeHistoryParams<M extends NativeHistoryMethod>(method: M, input: unknown): NativeHistoryParameters[M] {
  const parsed = parseDesktopJson(input, 64 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  const page = method === 'session.history.page'
  if ((!page && method !== 'session.history.index')
    || !fields(p, page ? (p && typeof p === 'object' && Object.hasOwn(p, 'liveProbes')
      ? ['target', 'before', 'limit', 'sourceRevision', 'liveProbes']
      : ['target', 'before', 'limit', 'sourceRevision']) : ['target', 'sourceRevision'])
    || !target(p.target) || !sourceRevision(p.sourceRevision)
    || (page && !((p.before === null || unsigned(p.before)) && unsigned(p.limit) && p.limit >= 1 && p.limit <= 200))) {
    throw new Error('Invalid native history parameters')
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
