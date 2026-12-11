import { mkdtemp, rm, stat, writeFile, appendFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { performance } from 'node:perf_hooks'
import { SessionManager, type SessionEntry } from '@earendil-works/pi-coding-agent'
import { describe, expect, it, vi } from 'vitest'
import { captureHistorySnapshot, openCachedSessionManager, openCurrentSessionSource, type PendingSessionSourceStat } from '../../../src/main/agent/agent-bridge/session-source'

// Isolate the public SessionManager implementation; avoid loading Agent/runtime
// exports from the SDK barrel in this pure-source fixture.
vi.mock('@earendil-works/pi-coding-agent', async () =>
  await import('../../../node_modules/@earendil-works/pi-coding-agent/dist/core/session-manager.js'))

const row = (id: string, parentId: string | null): SessionEntry => ({ type: 'message', id, parentId,
  timestamp: '2026-01-01T00:00:00Z', message: { role: 'user', timestamp: 1, content: 'synthetic' } })
const header = { type: 'session' as const, version: 3, id: 'synthetic', cwd: '/synthetic', timestamp: '2026-01-01T00:00:00Z' }

function capture(manager: SessionManager) {
  return captureHistorySnapshot(manager, 'hint', manager.getLeafId(), () => manager.getBranch())
}

describe('SDK session source capture reuse', () => {
  it('uses one membership read on an isolated receiver, retaining the original manager method', () => {
    const members = [row('a', null), row('b', 'a')]
    const getEntries = vi.fn(() => [...members])
    const buildContextEntries = vi.fn(function (this: SessionManager) { return [...this.getEntries()] })
    const manager = { getHeader: () => header, getEntries, getLeafId: () => 'b',
      getBranch: () => [...members], buildContextEntries } as unknown as SessionManager
    const result = capture(manager)
    expect(getEntries).toHaveBeenCalledOnce()
    expect(manager.getEntries).toBe(getEntries)
    expect(buildContextEntries.mock.contexts[0]).not.toBe(manager)
    expect(result.entries).toEqual([header, ...members])
    expect(result.contextEntries).toEqual(members)
    expect(result.contextEntries).not.toBe(result.entries)
    expect(Object.isFrozen(result.entries)).toBe(true)
  })

  it('borrows real SDK inMemory compaction members and leaves live leaf/membership untouched', () => {
    const a = row('a', null), b = row('b', 'a')
    const compact = { type: 'compaction', id: 'compact', parentId: 'b', timestamp: header.timestamp,
      firstKeptEntryId: 'b', summary: 'synthetic summary', tokensBefore: 20 } as SessionEntry
    const manager = SessionManager.inMemory('/synthetic', undefined, [header, a, b, compact, row('tail', 'compact')])
    const expected = manager.buildContextEntries()
    const entries = vi.spyOn(manager, 'getEntries')
    const result = capture(manager)
    expect(entries).toHaveBeenCalledOnce()
    expect(result.contextEntries).toEqual(expected)
    expect(result.contextEntries[1]).toBe(result.branch[1])
    expect(manager.getEntries()).toHaveLength(4)
    manager.branch('a')
    expect(capture(manager).contextEntries.map(entry => entry.id)).toEqual(['a'])
    expect(result.branch.at(-1)?.id).toBe('tail')
    expect(result.contextEntries.map(entry => entry.id)).toEqual(['compact', 'b', 'tail'])
  })

  it.each([12000, 36000])('records pure inMemory capture costs and exact memberships (%i)', count => {
    const members = Array.from({ length: count }, (_, i) => row(`e${i}`, i ? `e${i - 1}` : null))
    const manager = SessionManager.inMemory('/synthetic', undefined, [header, ...members])
    const measure = (read: () => unknown) => {
      for (let i = 0; i < 3; i++) read()
      const start = performance.now()
      for (let i = 0; i < 20; i++) read()
      return +((performance.now() - start) / 20).toFixed(3)
    }
    const oldMs = measure(() => [manager.getHeader(), ...manager.getEntries(), manager.getBranch(), manager.buildContextEntries()])
    const sharedMs = measure(() => capture(manager))
    const entries = vi.spyOn(manager, 'getEntries')
    expect(capture(manager).entries).toHaveLength(count + 1)
    expect(entries).toHaveBeenCalledOnce()
    process.stdout.write(`${JSON.stringify({ scope: 'pure-SDK-inMemory-membership-only', count, oldMs, sharedMs })}\n`)
  })
})

describe('successful SDK open cache hints', () => {
  it.each([1, 2, 3])('shares cached/current open and SDK migration result (v%i), then refreshes external append', async version => {
    const cwd = await mkdtemp(join(tmpdir(), 'pion-source-reuse-'))
    const path = join(cwd, 'session.jsonl')
    const managers = new Map<string, SessionManager>(), signatures = new Map<string, string>()
    const stats = new Map<string, PendingSessionSourceStat>()
    const open = vi.spyOn(SessionManager, 'open')
    try {
      const message = version === 1 ? { type: 'message', timestamp: header.timestamp,
        message: { role: 'user', timestamp: 1, content: 'legacy synthetic' } } : row('a', null)
      await writeFile(path, [ { ...header, version, cwd }, message ].map(entry => JSON.stringify(entry)).join('\n') + '\n')
      const cached = openCachedSessionManager(path, managers, signatures)
      const current = await openCurrentSessionSource(path, managers, signatures, stats)
      expect(current.manager).toBe(cached)
      expect(open).toHaveBeenCalledOnce()
      const file = await stat(path, { bigint: true })
      expect(current.signature).toBe(`${file.dev}:${file.ino}:${file.size}:${file.mtimeNs}:${file.ctimeNs}`)
      expect((await openCurrentSessionSource(path, managers, signatures, stats)).manager).toBe(cached)
      expect(open).toHaveBeenCalledOnce()
      await appendFile(path, JSON.stringify(row('append', cached.getLeafId())) + '\n')
      const refreshed = await openCurrentSessionSource(path, managers, signatures, stats)
      expect(refreshed.manager).not.toBe(cached)
      expect(refreshed.manager.getLeafId()).toBe('append')
      expect(open).toHaveBeenCalledTimes(2)
    } finally { open.mockRestore(); await rm(cwd, { recursive: true, force: true }) }
  })
})
