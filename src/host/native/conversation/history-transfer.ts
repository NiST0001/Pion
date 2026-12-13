import { createHash } from 'node:crypto'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { TurnTiming } from '../../../shared/conversation-timing'
import type { HistoryToolLink } from './history-file-changes'
import { finishHistory } from './history-work'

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

/** Private evidence for a fixed projection. Body chunks share a transfer
 * witness; each frozen index reply owns a separate scope-only witness.
 * Keep only scope checks here: never a reader, projection, codec or SDK entry. */
export class HistoryPublication {
  canReuse = true
  private delivered = false
  private readonly guards = new Set<() => void>()
  private base?: HistoryPublication
  private onLast?: (reusable: boolean) => void

  accept(owner: () => void, selected?: () => void): void {
    this.guards.add(owner)
    if (selected) this.guards.add(selected)
  }
  borrow(base: HistoryPublication): void { this.base = base }

  whenLastPublished(commit: (reusable: boolean) => void): void { this.onLast = commit }

  /** Called by the pipe only on a successful final response write callback. */
  publishedLast(): void {
    const commit = this.onLast
    this.onLast = undefined
    try { this.current() }
    catch { this.canReuse = false; return }
    finally { this.base = undefined }
    this.delivered = true
    commit?.(this.canReuse)
  }

  current(): void {
    if (this.base) {
      if (!this.base.canReuse) throw new Error('History base unavailable')
      this.base.current()
    }
    for (const guard of this.guards) guard()
  }

  reusable(): boolean {
    // A projected or queued final chunk is still speculative, even without media.
    if (!this.delivered || !this.canReuse || this.base) return false
    try { this.current(); return true } catch { return false }
  }
}

export const historyPublications = new WeakMap<object, HistoryPublication>()

/** Reader-only JSON; neither SDK entries nor untrusted response flags grant this fast path. */
export const encodedHistoryPages = new WeakMap<object, { plain: string; withImages?: string; checkImages?: () => void; last: boolean }>()
export function currentHistoryImages(page: object) {
  const check = encodedHistoryPages.get(page)?.checkImages
  try { check?.(); return check } catch { return undefined }
}
export const encodedHistoryIndexes = new WeakMap<object, { plain: string }>()

const fingerprint = (value: unknown): string => createHash('sha256').update(JSON.stringify(value)).digest('hex')

/** Include the full-tree provenance and selected context-edit gates consumed by
 * history-user-images, plus real timing/tool dependencies. Raw originals remain
 * private; these hashes are comparison evidence, never SDK IDs or clocks. */
export function historyTransferFingerprints(branch: readonly SessionEntry[],
  timings: ReadonlyMap<string, TurnTiming | null>, tools: ReadonlyMap<string, HistoryToolLink>,
  edited: ReadonlySet<string>): string[] {
  return finishHistory(scanHistoryFingerprints(branch, timings, tools, edited))
}

export function* scanHistoryFingerprints(branch: readonly SessionEntry[],
  timings: ReadonlyMap<string, TurnTiming | null>, tools: ReadonlyMap<string, HistoryToolLink>,
  edited: ReadonlySet<string>): Generator<void, string[]> {
  // The same assistant body serves its own row and every linked result. Use a
  // shared digest so raw arguments/thinking are serialized once, even when an
  // assistant has several calls. Keep exact call association and result origin.
  const shared = new WeakSet<object>()
  for (const link of tools.values()) { yield; shared.add(link.assistant) }
  const messages = new WeakMap<object, string>()
  const digest = (message: object) => {
    let hash = messages.get(message)
    if (hash === undefined) { hash = fingerprint(message); messages.set(message, hash) }
    return hash
  }
  const fingerprints: string[] = []
  for (const entry of branch) {
    yield
    const link = tools.get(entry.id)
    let dependency: unknown
    if (link) {
      const index = link.callPartIndex
      const content = link.assistant.content
      const exactPart = index !== undefined && Array.isArray(content) && Object.is(content[index], link.call)
      dependency = [link.assistantEntryId, digest(link.assistant), link.name, link.userEntryId,
        exactPart ? ['part', index] : ['linked', link.call],
        entry.type === 'message' && Object.is(entry.message, link.result) ? ['row'] : ['linked', digest(link.result)],
        edited.has(link.assistantEntryId)]
    }
    const raw = entry.type === 'message' && shared.has(entry.message) ? { ...entry, message: digest(entry.message) } : entry
    fingerprints.push(fingerprint([raw, timings.has(entry.id), timings.get(entry.id), dependency, edited.has(entry.id)]))
  }
  return fingerprints
}

/** Restart at the affected user turn, so already-rendered file/tool groups and
 * turn-ending receipts are replaced together, including append-only suffixes. */
export function historyTransferPrefix(previous: readonly string[], current: readonly string[],
  branch: readonly SessionEntry[]): number {
  return finishHistory(scanHistoryPrefix(previous, current, branch))
}

export function* scanHistoryPrefix(previous: readonly string[], current: readonly string[],
  branch: readonly SessionEntry[]): Generator<void, number> {
  if (previous === current) return current.length
  let prefix = 0
  while (prefix < previous.length && prefix < current.length && previous[prefix] === current[prefix]) { yield; prefix++ }
  if (prefix === previous.length && prefix === current.length) return prefix
  // A new user turn is independent; a result/receipt appended to an existing
  // turn must also replace that turn's earlier user/assistant rows.
  const next = branch[prefix]
  if (next?.type === 'message' && next.message.role === 'user') return prefix
  for (let index = Math.min(prefix, branch.length - 1); index >= 0; index--) {
    yield
    const entry = branch[index]!
    if (entry.type === 'message' && entry.message.role === 'user') return index
  }
  return 0
}
