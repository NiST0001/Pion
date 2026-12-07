import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import { parseTurnTiming, turnTimingFromEntry, turnTimingReceiptUser, PION_TURN_TIMING_TYPE,
  type TurnTiming, type TurnTimingRecord } from '../../../shared/conversation-timing'

// Match visible() on the original SDK message and content parts.
export const historyRedacted = (value: unknown): boolean => value !== null && typeof value === 'object'
  && 'redacted' in value && value.redacted === true

export interface HistoryAncestry {
  positions: ReadonlyMap<string, number>
  firstPosition(id: string): number
  timings: ReadonlyMap<string, TurnTiming | null>
  wanted: ReadonlySet<string>
  edited: ReadonlySet<string>
}

/** One pass for row positions, timing candidates, tool-result IDs and edits.
 * Timing keeps the same full-ancestry conflict rules as sessionTurnTimings(true).
 * Only physical timing receipts enter the second pass. */
export function* scanHistoryBranch(branch: readonly SessionEntry[]): Generator<void, HistoryAncestry> {
  const positions = new Map<string, number>()
  const duplicateFirst = new Map<string, number>()
  const receipts: Array<[number, SessionEntry]> = []
  const wanted = new Set<string>()
  const edited = new Set<string>()
  for (const [index, entry] of branch.entries()) {
    yield
    const previous = positions.get(entry.id)
    if (previous !== undefined && !duplicateFirst.has(entry.id)) duplicateFirst.set(entry.id, previous)
    positions.set(entry.id, index)
    if (entry.type === 'custom' && entry.customType === PION_TURN_TIMING_TYPE) receipts.push([index, entry])
    if (entry.type === 'context_edit') edited.add(entry.targetId)
    if (entry.type === 'message' && entry.message.role === 'toolResult') {
      const id = entry.message.toolCallId
      if (typeof id === 'string' && id.length > 0 && id.length <= 512 && !id.includes('\0')) wanted.add(id)
    }
  }
  const records = new Map<string, TurnTimingRecord>()
  const sources = new Map<string, string>()
  const rejected = new Set<string>()
  for (const [index, entry] of receipts) {
    yield
    const timing = turnTimingFromEntry(entry)
    const id = timing?.userEntryId ?? turnTimingReceiptUser(entry)
    if (id === undefined || duplicateFirst.has(id) || duplicateFirst.has(entry.id)) continue
    const position = positions.get(id)
    if (position === undefined || position >= index) continue
    const user = branch[position]
    if (user?.type !== 'message' || user.message.role !== 'user') continue
    if (!timing) { rejected.add(id); continue }
    const owner = sources.get(timing.inputId)
    if (owner !== undefined && owner !== id) { rejected.add(owner); rejected.add(id) }
    sources.set(timing.inputId, id)
    const previous = records.get(id)
    if (user.message.timestamp !== timing.startedAt || (previous && JSON.stringify(previous) !== JSON.stringify(timing))) {
      rejected.add(id)
    } else records.set(id, timing)
  }
  const timings = new Map<string, TurnTiming | null>()
  for (const [id, timing] of records) {
    yield
    const parsed = parseTurnTiming(timing)
    if (!rejected.has(id) && parsed) timings.set(id, parsed)
  }
  for (const id of rejected) { yield; timings.set(id, null) }
  const firstPosition = (id: string) => duplicateFirst.get(id) ?? positions.get(id) ?? -1
  return { positions, firstPosition, timings, wanted, edited }
}
