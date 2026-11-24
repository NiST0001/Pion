import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import { PION_MESSAGE_IDENTITY_TYPE, parseMessageIdentity } from '../../../shared/message-identities'
import type { NativeHistoryTarget } from '../../../shared/desktop-protocol/native-history'

export interface HistoryLiveEvidence {
  entryId: string
  /** Null is positive evidence that the SDK entry exists off the selected branch. */
  position: number | null
  inputId?: string
}

/** Scope and lineage are checked against the same verified disk snapshot as the page. */
export function historyLiveEvidence(all: FileEntry[], branch: SessionEntry[], target: NativeHistoryTarget,
  start: number, end: number, probes: readonly string[]): HistoryLiveEvidence[] {
  const sdk = new Set(probes.filter(key => key.startsWith('sdk:')).map(key => key.slice(4)))
  const inputs = new Set(probes.filter(key => key.startsWith('input:')).map(key => key.slice(6)))
  const positions = new Map(branch.map((entry, position) => [entry.id, position]))
  const evidence = new Map<string, HistoryLiveEvidence>()
  for (const entry of all) {
    if (entry.type === 'message' && sdk.has(entry.id)) {
      evidence.set(entry.id, { entryId: entry.id, position: positions.get(entry.id) ?? null })
    }
  }
  // Validate both directions before keeping any correlation, including conflicts
  // outside the requested range. Repeated receipts for the same pair are harmless.
  const byInput = new Map<string, string | null>()
  const byEntry = new Map<string, string | null>()
  const claim = (map: Map<string, string | null>, from: string, to: string) => {
    map.set(from, map.has(from) && map.get(from) !== to ? null : to)
  }
  branch.forEach((entry, receiptPosition) => {
    if (entry.type !== 'custom' || entry.customType !== PION_MESSAGE_IDENTITY_TYPE) return
    const data = parseMessageIdentity(entry.data)
    if (!data || data.cwd !== target.cwd || data.sessionPath !== target.sessionPath || data.sessionId !== target.sessionId
      || !data.inputId.startsWith(`${data.runtimeId}:message:`)) return
    const position = positions.get(data.entryId)
    if (position === undefined || position >= receiptPosition) return
    const message = branch[position]
    if (message?.type !== 'message' || message.message.role !== data.role) return
    claim(byInput, data.inputId, data.entryId)
    claim(byEntry, data.entryId, data.inputId)
  })
  for (const [inputId, entryId] of byInput) {
    if (entryId === null || byEntry.get(entryId) !== inputId) continue
    const position = positions.get(entryId)!
    if (inputs.has(inputId) || (position >= start && position < end)) {
      evidence.set(entryId, { entryId, inputId, position })
    }
  }
  return [...evidence.values()]
}
