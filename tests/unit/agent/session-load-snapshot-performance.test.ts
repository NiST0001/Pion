import { mkdtemp, rm, writeFile, stat } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { performance } from 'node:perf_hooks'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { captureHistorySnapshot } from '../../../src/main/agent/agent-bridge/session-source'

// The real Bridge prototype and real SDK source reader; no factory, runtime,
// profile, authentication or provider access. Only synthetic v3 files are opened.
function bridge() {
  return Object.assign(Object.create(AgentBridge.prototype), {
    sessionManagers: new Map(), sessionManagerSignatures: new Map(), sessionSourceStats: new Map()
  }) as Pick<AgentBridge, 'getSessionHistorySnapshot'> & {
    openSessionManager(path: string): SessionManager
    readPersistedSessionInfo(path: string): Promise<unknown>
  }
}

function fixture(cwd: string, count: number, id: string) {
  const timestamp = '2026-01-01T00:00:00.000Z'
  const lines = [JSON.stringify({ type: 'session', version: 3, id, timestamp, cwd })]
  for (let i = 0; i < count; i++) {
    const base = { id: `e${i}`, parentId: i ? `e${i - 1}` : null, timestamp }
    lines.push(JSON.stringify(i === count - 257
      ? { ...base, type: 'compaction', summary: 'synthetic compacted context', firstKeptEntryId: `e${count - 513}`, tokensBefore: 100000 }
      : { ...base, type: 'message', message: { role: 'user', timestamp: 1767225600000, content: [{ type: 'text', text: `row ${i} ${'x'.repeat(1024)}` }] } }))
  }
  return `${lines.join('\n')}\n`
}

async function timed<T>(read: () => T | Promise<T>) {
  const start = performance.now(), cpu = process.cpuUsage()
  const value = await read()
  const used = process.cpuUsage(cpu)
  return { value, wallMs: +(performance.now() - start).toFixed(2), cpuMs: +((used.user + used.system) / 1000).toFixed(2) }
}

const metrics = <T>(sample: Awaited<ReturnType<typeof timed<T>>>) => ({ wallMs: sample.wallMs, cpuMs: sample.cpuMs })

describe('real SDK synthetic session snapshot read stages', () => {
  it.each([12000, 36000])('records cold/warm Bridge membership and metadata scans (%i entries)', async count => {
    const root = await mkdtemp(join(tmpdir(), 'pion-bridge-load-'))
    const path = join(root, 'a.jsonl'), other = join(root, 'b.jsonl')
    await writeFile(path, fixture(root, count, '11111111-1111-4111-8111-111111111111'))
    await writeFile(other, fixture(root, 32, '22222222-2222-4222-8222-222222222222'))
    const before = await stat(path)
    const open = vi.spyOn(SessionManager, 'open')
    const branch = vi.spyOn(SessionManager.prototype, 'getBranch')
    const context = vi.spyOn(SessionManager.prototype, 'buildContextEntries')
    const entries = vi.spyOn(SessionManager.prototype, 'getEntries')
    const projection = vi.spyOn(SessionManager.prototype, 'buildSessionContext')
    try {
      const direct = await timed(() => SessionManager.open(path))
      const sdkContext = await timed(() => direct.value.buildContextEntries())
      expect(direct.value.getEntryCount()).toBe(count)
      expect(sdkContext.value).toHaveLength(513)
      const memberships = await timed(() => captureHistorySnapshot(direct.value, 'synthetic-stat-signature', direct.value.getLeafId(), () => direct.value.getBranch()))
      expect(memberships.value.contextEntries).toHaveLength(513)
      open.mockClear(); branch.mockClear(); context.mockClear(); entries.mockClear()
      const h = bridge()
      const cold = await timed(() => h.getSessionHistorySnapshot(path))
      expect(open).toHaveBeenCalledTimes(1)
      expect(branch).toHaveBeenCalledTimes(1)
      expect(context).toHaveBeenCalledTimes(1)
      expect(entries).toHaveBeenCalledTimes(1)
      expect(cold.value.entries).toHaveLength(count + 1)
      expect(cold.value.branch).toHaveLength(count)
      expect(cold.value.contextEntries).toHaveLength(513)
      expect(Object.isFrozen(cold.value.entries)).toBe(true)
      expect(Object.isFrozen(cold.value.branch[0])).toBe(false) // shallow membership freeze
      open.mockClear(); branch.mockClear(); context.mockClear(); entries.mockClear()
      const warm = await timed(() => h.getSessionHistorySnapshot(path))
      expect(warm.value).toBe(cold.value)
      const simultaneous = await timed(() => Promise.all(Array.from({ length: 3 }, () => h.getSessionHistorySnapshot(path))))
      expect(simultaneous.value.every(value => value === cold.value)).toBe(true)
      expect(open).not.toHaveBeenCalled(); expect(branch).not.toHaveBeenCalled()
      expect(context).not.toHaveBeenCalled(); expect(entries).not.toHaveBeenCalled()
      const metadata = await timed(() => h.readPersistedSessionInfo(path))
      expect(open).not.toHaveBeenCalled()
      expect(projection).toHaveBeenCalledTimes(1)
      expect(entries).toHaveBeenCalledTimes(1) // State fallback has its own SDK context projection
      await h.getSessionHistorySnapshot(other)
      open.mockClear(); branch.mockClear(); context.mockClear()
      const revisit = await timed(() => h.getSessionHistorySnapshot(path))
      expect(open).not.toHaveBeenCalled() // parsed manager map survives A -> B -> A
      expect(revisit.value).not.toBe(cold.value) // membership is a single-entry Bridge cache
      expect(branch).toHaveBeenCalledTimes(1); expect(context).toHaveBeenCalledTimes(1)
      const concurrentBridge = bridge()
      open.mockClear(); branch.mockClear(); context.mockClear()
      const simultaneousCold = await timed(() => Promise.all(Array.from({ length: 3 }, () => concurrentBridge.getSessionHistorySnapshot(path))))
      expect(simultaneousCold.value.every(value => value === simultaneousCold.value[0])).toBe(true)
      expect(open).toHaveBeenCalledTimes(1)
      expect(branch).toHaveBeenCalledTimes(1); expect(context).toHaveBeenCalledTimes(1)
      const cachedOnly = bridge()
      open.mockClear()
      const cachedThenCurrent = await timed(async () => {
        const cached = cachedOnly.openSessionManager(path)
        const snapshot = await cachedOnly.getSessionHistorySnapshot(path)
        expect(snapshot.entries[1]).toBe(cached.getEntries()[0])
      })
      expect(open).toHaveBeenCalledTimes(1) // cached/current share the successful SDK open hint
      const after = await stat(path)
      expect([after.size, after.mtimeMs]).toEqual([before.size, before.mtimeMs])
      process.stdout.write(`${JSON.stringify({ scope: 'synthetic-v3-real-SDK-and-Bridge-prototype-only', count, bytes: before.size,
        sdkOpen: metrics(direct), sdkContext: metrics(sdkContext), memberships: metrics(memberships), bridgeCold: metrics(cold), bridgeWarm: metrics(warm),
        simultaneousWarm: metrics(simultaneous), simultaneousCold: metrics(simultaneousCold), persistedMetadata: metrics(metadata), revisit: metrics(revisit),
        cachedThenCurrent: metrics(cachedThenCurrent) })}\n`)
    } finally {
      vi.restoreAllMocks()
      await rm(root, { recursive: true, force: true })
    }
  }, 30000)
})
