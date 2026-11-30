import { createHash } from 'node:crypto'
import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import type { TurnTiming } from '../../../shared/conversation-timing'
import { COMPUTER_USE_AGENT_SOURCE_FIELD, COMPUTER_USE_OBSERVE_TOOL, COMPUTER_USE_ACT_TOOL } from '../../../shared/computer-use-agent'
import type { HistoryToolLink } from './history-file-changes'

const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const computerTool = (v: unknown) => v === COMPUTER_USE_OBSERVE_TOOL || v === COMPUTER_USE_ACT_TOOL
const computerContent = (v: unknown) => Array.isArray(v) && v.some(part => record(part)
  && (Object.hasOwn(part, COMPUTER_USE_AGENT_SOURCE_FIELD) || (part.type === 'toolCall' && computerTool(part.name))))

/** Include the full-tree provenance and selected context-edit gates consumed by
 * history-user-images, plus real timing/tool dependencies. Raw originals remain
 * private; these hashes are comparison evidence, never SDK IDs or clocks. */
export function historyTransferFingerprints(entries: readonly FileEntry[], branch: readonly SessionEntry[],
  timings: ReadonlyMap<string, TurnTiming | null>, tools: ReadonlyMap<string, HistoryToolLink>): string[] {
  const header: unknown = entries[0]
  const imagesBlocked = !record(header) || header.parentSession != null || entries.some(entry => {
    if (Object.hasOwn(entry, COMPUTER_USE_AGENT_SOURCE_FIELD)) return true
    switch (entry.type) {
      case 'custom': return entry.customType === 'pion.computer-use.retained.v1'
      case 'custom_message': return computerContent(entry.content)
      case 'context_edit': return computerContent(entry.replacement?.content)
      case 'message': return Object.hasOwn(entry.message, COMPUTER_USE_AGENT_SOURCE_FIELD)
        || ('toolName' in entry.message && computerTool(entry.message.toolName))
        || ('content' in entry.message && computerContent(entry.message.content))
      default: return false
    }
  })
  const edited = new Set(branch.flatMap(entry => entry.type === 'context_edit' ? [entry.targetId] : []))
  return branch.map(entry => {
    const link = tools.get(entry.id)
    return createHash('sha256').update(JSON.stringify([entry.id, entry, timings.has(entry.id), timings.get(entry.id), link,
      imagesBlocked, edited.has(entry.id), link ? edited.has(link.assistantEntryId) : false])).digest('hex')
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
