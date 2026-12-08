import { resolve } from 'node:path'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import { stripComputerUseAgentImages } from '../../../shared/computer-use-agent'
import { deriveSessionTaskRuns, taskHistorySnapshotFromEntry, taskHistorySnapshotFromResult, type SessionTaskHistoryEvent } from '../../../shared/task-history'
import { messageText, messageThinking, messageTimestamp, messageToolCalls } from '../../../shared/types'
import type { ForkMessageOption, SessionEntriesPage, SessionHistoryIndex, SessionTaskRun, WireEntry, WireMessage } from '../../../shared/types'
import { filterToolResults, sessionBranch, sessionMode, sessionTasks, sessionTurnTimings, toWireEntry, toolCallIds } from '../wire'
import { projectAgentDisplay } from './display-projection'

export interface HistoryEntries {
  entries: SessionEntry[]
  leafId: string | null
}

export function projectHistoryEntries(result: HistoryEntries): { entries: WireEntry[]; leafId: string | null } {
  let branch: SessionEntry[] = []
  try { branch = sessionBranch(result.entries, result.leafId) } catch { /* Legacy full-tree reads retain unknown timing when ancestry is incomplete. */ }
  const timings = sessionTurnTimings(branch)
  return { entries: result.entries.map(entry => projectAgentDisplay(toWireEntry(stripComputerUseAgentImages(entry), timings.get(entry.id)))), leafId: result.leafId }
}

export function projectHistoryIndex(target: string, entries: readonly SessionEntry[], leafId: string | null): SessionHistoryIndex {
  let ordinal = 0
  let pendingResponse = -1
  const landmarks: SessionHistoryIndex['landmarks'] = []
  entries.forEach((entry, entryIndex) => {
    if (entry.type !== 'message') return
    if (entry.message.role === 'user') {
      ordinal += 1
      const snippet = messageText(entry.message as unknown as WireMessage)
        .replace(/\s+/g, ' ')
        .trim()
        .slice(0, 180)
      landmarks.push({
        entryId: entry.id,
        entryIndex,
        ordinal,
        snippet: snippet || '(空消息)',
        messageTimestamp: messageTimestamp(entry.message as unknown as WireMessage),
        timestamp: String(entry.timestamp)
      })
      pendingResponse = landmarks.length - 1
      return
    }
    if (entry.message.role !== 'assistant' || pendingResponse < 0) return
    const responseSnippet = messageText(entry.message as unknown as WireMessage)
      .replace(/\s+/g, ' ')
      .trim()
      .slice(0, 220)
    if (!responseSnippet) return
    landmarks[pendingResponse] = { ...landmarks[pendingResponse], responseSnippet }
    pendingResponse = -1
  })
  return {
    sessionPath: resolve(target),
    leafId,
    totalEntries: entries.length,
    landmarks
  }
}

export function projectSessionTaskHistory(entries: readonly SessionEntry[]): SessionTaskRun[] {
  const events: SessionTaskHistoryEvent[] = []

  for (const entry of entries) {
    const customSnapshot = taskHistorySnapshotFromEntry(entry)
    if (customSnapshot !== undefined) {
      events.push({ kind: 'snapshot', ...customSnapshot })
      continue
    }
    if (entry.type !== 'message') continue
    if (entry.message.role === 'user') {
      events.push({
        kind: 'user',
        key: entry.id,
        entryId: entry.id,
        prompt: messageText(entry.message as unknown as WireMessage),
        timestamp: String(entry.timestamp)
      })
      continue
    }
    if (entry.message.role !== 'toolResult') continue
    const message = entry.message as unknown as { toolName?: unknown }
    const snapshot = taskHistorySnapshotFromResult(message.toolName, message)
    if (snapshot !== undefined) events.push({ kind: 'snapshot', ...snapshot })
  }

  return deriveSessionTaskRuns(events)
}

export function projectHistoryPage(result: HistoryEntries, before: number | undefined, limit: number): SessionEntriesPage {
  const branch = sessionBranch(result.entries, result.leafId)
  const timings = sessionTurnTimings(branch)

  const total = branch.length
  const end = typeof before === 'number' && Number.isFinite(before)
    ? Math.min(Math.max(Math.trunc(before), 0), total)
    : total
  const pageSize = Math.min(Math.max(Math.trunc(limit) || 160, 1), 240)
  let sliceEnd = end
  if (before === undefined) {
    // Only the implicit latest window omits a non-displayable tail. Cursor
    // positions remain physical branch-entry offsets: end still covers that
    // tail, so omitted metadata does not look like another forward page.
    while (sliceEnd > 0) {
      const entry = branch[sliceEnd - 1]
      if (entry.type === 'compaction' && typeof entry.summary === 'string') break
      if (entry.type === 'message') {
        const message = entry.message as unknown as WireMessage
        if (message.role === 'user') break
        if (message.role === 'assistant') {
          const error = message.stopReason === 'error'
            || (message.stopReason === undefined && typeof message.errorMessage === 'string'
              && message.errorMessage.trim() !== ''
              && !/^request (?:was )?aborted[.!]?$/i.test(message.errorMessage.trim()))
          const rootCall = messageToolCalls(message).some((call) =>
            typeof call.id === 'string' && typeof call.name === 'string'
            && typeof (call as unknown as Record<string, unknown>).parentToolCallId !== 'string')
          if (messageText(message) !== '' || messageThinking(message) !== '' || error || rootCall) break
        }
      }
      sliceEnd--
    }
  }
  const start = Math.max(0, sliceEnd - pageSize)
  const entries = branch.slice(start, sliceEnd)
  const toolResults = filterToolResults(branch, toolCallIds(entries))

  return {
    entries: entries.map(entry => projectAgentDisplay(toWireEntry(stripComputerUseAgentImages(entry), timings.get(entry.id)))),
    toolResults: toolResults.map(entry => projectAgentDisplay(toWireEntry(stripComputerUseAgentImages(entry)))),
    start,
    end,
    total,
    leafId: result.leafId,
    mode: sessionMode(branch),
    taskSnapshot: sessionTasks(branch, result.leafId)
  }
}

export function projectForkMessages(entries: readonly SessionEntry[]): ForkMessageOption[] {
  return entries.flatMap((entry) => {
    if (entry.type !== 'message' || entry.message.role !== 'user') return []
    const text = messageText(entry.message as unknown as WireMessage)
    return text ? [{ entryId: entry.id, text }] : []
  })
}
