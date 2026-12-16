import { createHash } from 'node:crypto'
import { statSync, type BigIntStats } from 'node:fs'
import { stat } from 'node:fs/promises'
import { isAbsolute, resolve } from 'node:path'
import { SessionManager, type SessionEntry } from '@earendil-works/pi-coding-agent'
import type { NativeHistorySourceSnapshot } from '../../../host/native/conversation/history-reader'
import type { AgentMode } from '../../../shared/types'

/** Only the first JSONL record changes during migration. Keep the separator and all later bytes as one view. */
export function sessionFileParts(content: Buffer) {
  const newline = content.indexOf(0x0a)
  const end = newline < 0 ? content.length : newline
  const header = JSON.parse(content.toString('utf8', 0, end)) as { type?: string; id?: string; cwd?: string; parentSession?: string }
  return { header, body: content.subarray(end) }
}

interface OpenSource {
  manager: SessionManager
  signature: string
}

export interface PendingSessionSourceStat {
  read: Promise<BigIntStats | undefined>
  waiters: number
  removed?: true
  opened?: OpenSource
}

function sourceSignature(file: BigIntStats): string {
  return `${file.dev}:${file.ino}:${file.size}:${file.mtimeNs}:${file.ctimeNs}`
}

// Both entry points register the successful SDK open, including migration writes.
function rememberOpenedSource(target: string, manager: SessionManager, managers: Map<string, SessionManager>,
  signatures: Map<string, string>): OpenSource {
  const signature = sourceSignature(statSync(target, { bigint: true }))
  managers.set(target, manager)
  signatures.set(target, signature)
  return { manager, signature }
}

// Bridge owns the maps and retires sources during session mutations.
export function openCachedSessionManager(sessionPath: string, managers: Map<string, SessionManager>, signatures: Map<string, string>): SessionManager {
  const target = resolve(sessionPath)
  const cached = managers.get(target)
  if (cached) return cached
  const manager = SessionManager.open(target)
  return rememberOpenedSource(target, manager, managers, signatures).manager
}

export async function openCurrentSessionSource(sessionPath: string, managers: Map<string, SessionManager>, signatures: Map<string, string>,
  stats: Map<string, PendingSessionSourceStat>,
  assertSourceCurrent?: () => void): Promise<OpenSource> {
  assertSourceCurrent?.()
  const target = resolve(sessionPath)
  // Warm readers share the freshness stat. Cold readers share the successful
  // open below; deletion can retire either observation while waiters consume it.
  let pending = stats.get(target)
  if (!pending) {
    pending = { read: managers.has(target) ? stat(target, { bigint: true }) : Promise.resolve(undefined), waiters: 0 }
    stats.set(target, pending)
  }
  pending.waiters++
  try {
    const file = await pending.read
    // SDK open can migrate/repair. Recheck owner and deletion immediately before it.
    assertSourceCurrent?.()
    if (pending.removed) throw new Error('会话不存在')
    const cached = managers.get(target)
    const cachedSignature = signatures.get(target)
    const opened = pending.opened
    // Reuse the successful open already consumed by a live waiter.
    if (opened && cached === opened.manager && cachedSignature === opened.signature) return opened
    const signature = file && sourceSignature(file)
    if (cached && signature && cachedSignature === signature) return { manager: cached, signature }
    const manager = SessionManager.open(target)
    assertSourceCurrent?.()
    if (pending.removed) throw new Error('会话不存在')
    pending.opened = rememberOpenedSource(target, manager, managers, signatures)
    return pending.opened
  } finally {
    if (--pending.waiters === 0 && stats.get(target) === pending) stats.delete(target)
  }
}

export async function withListedSessionOpen<T extends { manager: SessionManager }>(sessionPath: string, assertCurrent: (() => void) | undefined,
  assertLoadAllowed: (path: string) => void, openSource: (path: string, guard: () => void) => Promise<T>): Promise<T & { path: string }> {
  const path = resolve(sessionPath)
  const guard = () => { assertCurrent?.(); assertLoadAllowed(path) }
  guard()
  let source: T
  try {
    source = await openSource(path, guard)
    guard()
    if (!source.manager.getSessionFile()) throw new Error('会话文件无效')
  } catch (error) {
    if (assertCurrent) {
      assertCurrent()
      throw error
    }
    throw new Error('会话不存在')
  }
  return { ...source, path }
}

export function matchesListedSession(manager: SessionManager, cwd: string, expected: { cwd: string; sessionId: string }): boolean {
  return manager.getHeader()?.id === expected.sessionId && !!cwd && isAbsolute(cwd) && resolve(cwd) === expected.cwd
}

interface NativeSessionTarget {
  cwd: string
  sessionPath: string | null
  sessionId: string | null
}

// This selects from existing candidates only. Availability/ownership stays with
// the caller; the requested SDK ID is checked against its later state receipt.
export function selectExistingNativeBackend<T extends { cwd: string; sessionPath?: string }>(
  target: NativeSessionTarget | null, candidates: () => Iterable<T>, available: (candidate: T) => boolean
): T | null {
  if (target === null || (target?.sessionPath === null && target?.sessionId === null)) return null
  const valid = (value: unknown): value is string => typeof value === 'string'
    && value.length > 0 && !value.includes('\0')
  if (!target || !valid(target.cwd) || !isAbsolute(target.cwd)
    || !valid(target.sessionPath) || !isAbsolute(target.sessionPath) || !valid(target.sessionId)
    || resolve(target.cwd) !== target.cwd || resolve(target.sessionPath) !== target.sessionPath) {
    throw new Error('Native conversation identity is incomplete')
  }
  const matching = [...candidates()].filter(candidate => candidate.cwd === target.cwd
    && candidate.sessionPath === target.sessionPath)
  if (matching.length === 0) return null
  if (matching.length !== 1 || !available(matching[0])) {
    throw new Error('Native conversation backend is retired')
  }
  return matching[0]
}

export interface SessionBranchMembership {
  path: string
  count: number
  leafId: string | null
  branch: SessionEntry[]
  mode?: AgentMode
  history?: { signature: string; snapshot: SessionHistorySnapshot }
}

export function captureSessionBranch(cache: WeakMap<SessionManager, SessionBranchMembership>, path: string,
  manager: SessionManager): SessionBranchMembership {
  const prior = cache.get(manager)
  const leafId = manager.getLeafId()
  const count = manager.getEntryCount()
  if (prior?.path === path && prior.leafId === leafId && prior.count === count) return prior
  const branch = manager.getBranch() // SDK returns a fresh membership array; entries are borrowed.
  Object.freeze(branch)
  const membership = { path, leafId, count, branch }
  cache.set(manager, membership)
  return membership
}

export type SessionHistorySnapshot = NativeHistorySourceSnapshot & { readonly contextEntries: readonly SessionEntry[] }

export function captureHistorySnapshot(manager: SessionManager, signature: string, leafId: string | null,
  captureBranch: () => SessionEntry[]): SessionHistorySnapshot {
  const header = manager.getHeader()
  if (!header) throw new Error('会话不存在')
  // Capture all three memberships synchronously at this exact manager/leaf.
  // SDK owns compaction ordering; the arrays borrow the original SDK entries.
  const members = manager.getEntries()
  // This read-only receiver borrows the actual SDK manager's leaf/index. Its
  // context method reuses this membership without mutating the original manager.
  const scope: SessionManager = Object.create(manager)
  scope.getEntries = () => members
  const branch = captureBranch()
  const contextEntries = Object.freeze(scope.buildContextEntries())
  const entries = members as (SessionEntry | typeof header)[]
  entries.unshift(header)
  Object.freeze(entries)
  return Object.freeze({ sessionId: header.id, entries, branch, contextEntries, leafId, immutableEntries: true as const,
    sourceRevision: `nh1:${createHash('sha256').update(signature).update('\0').update(JSON.stringify(leafId)).digest('hex')}` })
}
