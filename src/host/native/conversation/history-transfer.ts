import { createHash } from 'node:crypto'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { TurnTiming } from '../../../shared/conversation-timing'
import type { HistoryToolLink } from './history-file-changes'
import type { HistoryImageSource } from './history-user-images'

/** The same host check within one lifetime needs one publication witness,
 * however many pages use it. Never key this by a path or peer revision. */
export function scopedHistoryGuards(scope: () => void): (source: () => void) => () => void {
  const known = new WeakMap<() => void, () => void>()
  return source => {
    let check = known.get(source)
    if (!check) {
      check = () => { scope(); source() }
      known.set(source, check)
    }
    return check
  }
}

/** Private evidence for a fixed projection, including pages with no image slots.
 * Keep only scope checks here: never a reader, projection, codec or SDK entry. */
export class HistoryPublication {
  canReuse = true
  private readonly guards = new Set<() => void>()
  private base?: HistoryPublication

  accept(owner: () => void, selected?: () => void): void {
    this.guards.add(owner)
    if (selected) this.guards.add(selected)
  }
  borrow(base: HistoryPublication): void { this.base = base }
  publishedLast(): void { this.base = undefined }

  current(): void {
    if (this.base) {
      if (!this.base.canReuse) throw new Error('History base unavailable')
      this.base.current()
    }
    for (const guard of this.guards) guard()
  }

  reusable(): boolean {
    // Never chain speculative media renewals behind an unpublished renewal.
    if (!this.canReuse || this.base) return false
    try { this.current(); return true } catch { return false }
  }
}

export const historyPublications = new WeakMap<object, HistoryPublication>()

const fingerprint = (value: unknown): string => createHash('sha256').update(JSON.stringify(value)).digest('hex')

/** Include the full-tree provenance and selected context-edit gates consumed by
 * history-user-images, plus real timing/tool dependencies. Raw originals remain
 * private; these hashes are comparison evidence, never SDK IDs or clocks. */
export function historyTransferFingerprints(branch: readonly SessionEntry[],
  timings: ReadonlyMap<string, TurnTiming | null>, tools: ReadonlyMap<string, HistoryToolLink>,
  { blocked: imagesBlocked, edited }: HistoryImageSource): string[] {
  // Shared assistant payloads are hashed once per pinned pass. Keep the raw
  // entry and every other resolved link field in the row fingerprint.
  const assistants = new WeakMap<HistoryToolLink['assistant'], string>()
  const assistantDigest = (assistant: HistoryToolLink['assistant']): string => {
    let digest = assistants.get(assistant)
    if (digest === undefined) {
      digest = fingerprint(assistant)
      assistants.set(assistant, digest)
    }
    return digest
  }
  return branch.map(entry => {
    const link = tools.get(entry.id)
    // The usual link points at this very row's message. Hash that full body
    // (which can include original image bytes) once, via the entry. Preserve
    // exact association and hash a distinct linked result in full if present.
    const dependency = link && { ...link, assistant: assistantDigest(link.assistant),
      result: entry.type === 'message' && Object.is(entry.message, link.result) ? ['row'] : ['linked', link.result] }
    return fingerprint([entry.id, entry, timings.has(entry.id), timings.get(entry.id), dependency,
      imagesBlocked, edited.has(entry.id), link ? edited.has(link.assistantEntryId) : false])
  })
}

/** Restart at the affected user turn, so already-rendered file/tool groups and
 * turn-ending receipts are replaced together, including append-only suffixes. */
export function historyTransferPrefix(previous: readonly string[], current: readonly string[],
  branch: readonly SessionEntry[]): number {
  let prefix = 0
  while (prefix < previous.length && prefix < current.length && previous[prefix] === current[prefix]) prefix++
  if (prefix === previous.length && prefix === current.length) return prefix
  // A new user turn is independent; a result/receipt appended to an existing
  // turn must also replace that turn's earlier user/assistant rows.
  const next = branch[prefix]
  if (next?.type === 'message' && next.message.role === 'user') return prefix
  for (let index = Math.min(prefix, branch.length - 1); index >= 0; index--) {
    const entry = branch[index]!
    if (entry.type === 'message' && entry.message.role === 'user') return index
  }
  return 0
}
