/**
 * SDK 会话形状 -> 渲染进程 wire 类型的映射与判定。
 */
import type { SessionEntry, SessionTreeNode } from '@earendil-works/pi-coding-agent'
import type { AgentMode, SessionTask, TreeNodeLite, WireEntry, WireMessage } from '../../shared/types'
import { taskSnapshotFromEntry, taskSnapshotFromResult } from '../../shared/task-history'
import { messageText, messageToolCalls } from '../../shared/types'
import { promptPreview } from './utils'
import { parseTurnTiming, turnTimingFromEntry, turnTimingReceiptUser, type TurnTiming, type TurnTimingRecord } from '../../shared/conversation-timing'

/** Derive the current build/plan mode from Oneiron plan-mode-state custom entries. */
export function sessionMode(entries: readonly SessionEntry[], end = entries.length): AgentMode {
  for (let i = end - 1; i >= 0; i--) {
    const entry = entries[i]
    if (entry.type !== 'custom') continue
    const record = entry as unknown as Record<string, unknown>
    if (record.customType !== 'plan-mode-state') continue
    const data = record.data
    const enabled = data && typeof data === 'object'
      ? (data as Record<string, unknown>).enabled
      : undefined
    if (typeof enabled === 'boolean') return enabled ? 'plan' : 'build'
  }
  return 'build'
}

export function sessionForkPoints(branch: readonly SessionEntry[], leafId: string | null) {
  const points = branch.flatMap(entry => entry.type === 'message' && entry.message.role === 'user'
    ? [{ entryId: entry.id, preview: messageText(entry.message as unknown as WireMessage) }] : [])
  return { leafId, points }
}

/** Physical JSONL order contains abandoned branches; UI paging follows only ancestry. */
export function sessionBranch(entries: SessionEntry[], leafId: string | null): SessionEntry[] {
  const byId = new Map(entries.map((entry) => [entry.id, entry]))
  const branch: SessionEntry[] = []
  const visited = new Set<string>()
  let id = leafId
  while (id !== null) {
    const entry = byId.get(id)
    if (!entry || visited.has(id)) throw new Error('会话分支不完整，无法读取历史')
    visited.add(id)
    branch.push(entry)
    id = entry.parentId
  }
  return branch.reverse()
}

/** Timing receipts are display evidence on this ancestry only, independent of page bounds.
 * Verified disk history can also publish explicit rejections for uniquely scoped users.
 */
export function sessionTurnTimings(branchEntries: SessionEntry[]): Map<string, TurnTiming>
export function sessionTurnTimings(branchEntries: SessionEntry[], includeRejected: true): Map<string, TurnTiming | null>
export function sessionTurnTimings(branchEntries: SessionEntry[], includeRejected = false): Map<string, TurnTiming | null> {
  const counts = new Map<string, number>()
  const users = new Map<string, { index: number; timestamp: unknown }>()
  branchEntries.forEach((entry, index) => {
    counts.set(entry.id, (counts.get(entry.id) ?? 0) + 1)
    if (entry.type === 'message' && entry.message.role === 'user') {
      users.set(entry.id, { index, timestamp: entry.message.timestamp })
    }
  })
  const records = new Map<string, TurnTimingRecord>()
  const sources = new Map<string, string>()
  const rejected = new Set<string>()
  branchEntries.forEach((entry, index) => {
    const record = turnTimingFromEntry(entry)
    if (includeRejected) {
      // Only a recognized receipt after its exact SDK user on this ancestry
      // can retire evidence or claim an input ID. Unknown references stay absent.
      const id = record?.userEntryId ?? turnTimingReceiptUser(entry)
      const user = id === undefined ? undefined : users.get(id)
      if (id === undefined || !user || user.index >= index || counts.get(id) !== 1 || counts.get(entry.id) !== 1) return
      if (!record) { rejected.add(id); return }
    }
    if (!record) return
    const user = users.get(record.userEntryId)
    const owner = sources.get(record.inputId)
    if (owner !== undefined && owner !== record.userEntryId) {
      rejected.add(owner); rejected.add(record.userEntryId)
    }
    sources.set(record.inputId, record.userEntryId)
    const previous = records.get(record.userEntryId)
    if (!user || counts.get(record.userEntryId) !== 1 || counts.get(entry.id) !== 1
      || user.index >= index || user.timestamp !== record.startedAt
      || (previous && JSON.stringify(previous) !== JSON.stringify(record))) {
      rejected.add(record.userEntryId)
      return
    }
    records.set(record.userEntryId, record)
  })
  const timings = new Map<string, TurnTiming | null>()
  for (const [id, record] of records) {
    const timing = parseTurnTiming(record)
    if (!rejected.has(id) && timing) timings.set(id, timing)
  }
  if (includeRejected) for (const id of rejected) timings.set(id, null)
  return timings
}

/** Latest valid full task snapshot on the selected branch, not the visible page.
 * Follow parent ids so an abandoned branch cannot resurrect its task list.
 */
export function sessionTasks(entries: SessionEntry[], leafId: string | null): SessionTask[] {
  const byId = new Map(entries.map((entry) => [entry.id, entry]))
  const visited = new Set<string>()
  let id = leafId
  while (id && !visited.has(id)) {
    visited.add(id)
    const entry = byId.get(id)
    if (!entry) break
    const snapshot = tasksAt(entry)
    if (snapshot !== undefined) return snapshot
    id = entry.parentId
  }
  return []
}

/** HistoryReader has already resolved the selected ancestry, oldest first. */
export function branchTasks(branch: readonly SessionEntry[]): SessionTask[] {
  for (let i = branch.length - 1; i >= 0; i--) {
    const snapshot = tasksAt(branch[i])
    if (snapshot !== undefined) return snapshot
  }
  return []
}

function tasksAt(entry: SessionEntry): SessionTask[] | undefined {
  const custom = taskSnapshotFromEntry(entry)
  if (custom !== undefined || entry.type !== 'message') return custom
  const message = entry.message as unknown as WireMessage
  if (message.role === 'toolResult') return taskSnapshotFromResult(message.toolName, message)
}

function isToolResult(entry: SessionEntry): boolean {
  const record = entry as unknown as { type?: string; message?: WireMessage }
  return record.type === 'message' && record.message?.role === 'toolResult'
}

function toolResultId(entry: SessionEntry): string | undefined {
  if (!isToolResult(entry)) return undefined
  const record = entry as unknown as { message?: Record<string, unknown> }
  return typeof record.message?.toolCallId === 'string' ? record.message.toolCallId : undefined
}

/** Collect tool-call ids issued by the assistant entries in a window. */
export function toolCallIds(entries: SessionEntry[]): Set<string> {
  const ids = new Set<string>()
  for (const entry of entries) {
    if (entry.type !== 'message' || entry.message.role !== 'assistant') continue
    for (const call of messageToolCalls(entry.message as unknown as WireMessage)) {
      if (typeof call.id === 'string') ids.add(call.id)
    }
  }
  return ids
}

/** Tool-result entries (possibly outside the window) whose call id is in ids. */
export function filterToolResults(entries: SessionEntry[], ids: Set<string>): SessionEntry[] {
  return entries.filter((entry) => {
    const id = toolResultId(entry)
    return id !== undefined && ids.has(id)
  })
}

export function toWireEntry(entry: SessionEntry, timing?: TurnTiming): WireEntry {
  const wire: WireEntry = {
    type: entry.type,
    id: entry.id,
    parentId: entry.parentId,
    timestamp: entry.timestamp
  }
  const record = entry as unknown as Record<string, unknown>
  if (entry.type === 'message') {
    const message = record.message as WireMessage
    const safeTiming = message.role === 'user' ? parseTurnTiming(timing) : undefined
    wire.message = safeTiming ? { ...message, _pionTurnTiming: safeTiming } : message
  } else if (entry.type === 'compaction') {
    wire.summary = record.summary as string
    if (typeof record.firstKeptEntryId === 'string') wire.firstKeptEntryId = record.firstKeptEntryId
    if (typeof record.tokensBefore === 'number' && Number.isFinite(record.tokensBefore)) {
      wire.tokensBefore = record.tokensBefore
    }
  } else if (entry.type === 'custom') {
    if (typeof record.customType === 'string') wire.customType = record.customType
    wire.data = record.data
  }
  return wire
}

export function toTreeNodeLite(node: SessionTreeNode): TreeNodeLite {
  const entry = node.entry as unknown as Record<string, unknown>
  const message = entry.message as WireMessage | undefined
  let kind: TreeNodeLite['kind'] = 'other'
  let snippet = ''
  if (message?.role === 'user') {
    kind = 'user'
    snippet = promptPreview(messageText(message), 90, false)
  } else if (message?.role === 'assistant') {
    kind = 'assistant'
    snippet = promptPreview(messageText(message), 70, false)
  } else if (node.entry.type === 'compaction') {
    kind = 'compaction'
    snippet = '上下文压缩点'
  } else if (node.entry.type === 'branch_summary') {
    kind = 'other'
    snippet = '分支摘要'
  } else {
    snippet = node.entry.type
  }
  return {
    id: node.entry.id,
    parentId: node.entry.parentId,
    kind,
    snippet: snippet || '(空)',
    label: node.label,
    children: node.children.map(toTreeNodeLite)
  }
}
