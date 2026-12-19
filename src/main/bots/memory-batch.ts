import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { BotTurnEntry } from '../../shared/bots'
import { writeAtomicJson } from '../atomic-json-file'
import { dialogueEntry } from './dialogue'
import { readJson } from './repository'

// Store only SDK identities. Early eviction consumes a prefix without moving
// the next regular boundary (e.g. turns 32, 64, ...).
interface Batch {
  session: string
  completed: number
  pending: string[][]
}

export function memoryBatch(path: string) {
  let batch: Batch | undefined
  return async (session: string, branch: SessionEntry[], firstRecent: number, interval: number,
    extract: (entries: BotTurnEntry[]) => Promise<void>, turn?: BotTurnEntry[]) => {
    batch ??= await readJson(path, { session, completed: 0, pending: [] })
    if (batch.session !== session) batch = { session, completed: 0, pending: [] }
    if (turn) {
      batch.pending.push(turn.map(entry => entry.id))
      batch.completed++
      await writeAtomicJson(path, batch)
    }
    if (!batch.pending.length) return false
    const full = batch.completed >= interval
    const recent = new Set(branch.slice(firstRecent).map(entry => entry.id))
    const due = full ? batch.pending : batch.pending.filter(ids => !recent.has(ids[0]!))
    if (!due.length) return false
    const ids = new Set(due.flat())
    const entries: BotTurnEntry[] = []
    for (const entry of branch) {
      if (!ids.has(entry.id)) continue
      const message = dialogueEntry(entry)
      if (message) entries.push(message)
    }
    if (entries.length) await extract(entries)
    batch.pending = batch.pending.filter(idsInTurn => !ids.has(idsInTurn[0]!))
    if (full) batch.completed = 0
    await writeAtomicJson(path, batch)
    return entries.length > 0
  }
}
