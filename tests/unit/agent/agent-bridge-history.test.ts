import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { CURRENT_SESSION_VERSION, SessionManager, type SessionEntry } from '@earendil-works/pi-coding-agent'
import { describe, expect, it, vi } from 'vitest'
import { AgentBridge, projectAgentDisplay } from '../../../src/main/agent/agent-bridge'
import { projectAgentDisplay as displayProjection } from '../../../src/main/agent/agent-bridge/display-projection'
import { selectExistingNativeBackend } from '../../../src/main/agent/agent-bridge/session-source'
import { sessionBranch, sessionTurnTimings, toWireEntry } from '../../../src/main/agent/wire'
import { scanHistoryBranch } from '../../../src/host/native/conversation/history-branch'
import { finishHistory } from '../../../src/host/native/conversation/history-work'
import { messageText, messageToolCalls, type WireMessage } from '../../../src/shared/types'

const io = vi.hoisted(() => ({ stat: vi.fn(), statSync: vi.fn() }))
vi.mock('node:fs/promises', async original => ({ ...await original<typeof import('node:fs/promises')>(), stat: io.stat }))
vi.mock('node:fs', async original => ({ ...await original<typeof import('node:fs')>(), statSync: io.statSync }))

const timing = { startedAt: 10, finishedAt: 30, durationMs: 20, outcome: 'completed' as const }
const entry = (id: string, parentId: string | null, fields: Record<string, unknown>): SessionEntry => ({
  id, parentId, timestamp: '2026-01-01T00:00:00.000Z', ...fields
}) as unknown as SessionEntry
const user = (id = 'user', parentId: string | null = null, timestamp: unknown = 10) => entry(id, parentId, {
  type: 'message', message: { role: 'user', timestamp, content: 'same' }
})
const receipt = (id = 'receipt', parentId = 'user', patch: Record<string, unknown> = {}) => entry(id, parentId, {
  type: 'custom', customType: 'pion-turn-timing',
  data: { version: 1, userEntryId: 'user', inputId: 'source', ...timing, ...patch }
})

function harness(entries: SessionEntry[], leafId: string) {
  const getActiveEntries = vi.fn(async () => ({ entries: [...entries], leafId }))
  const getState = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), { getActiveEntries, getState }) as AgentBridge
  return { bridge, getActiveEntries, getState }
}

describe('native existing session selection', () => {
  it('returns the original exact backend and rejects ambiguity before checking availability', () => {
    const cwd = resolve('/fixture/project')
    const sessionPath = join(cwd, 'saved.jsonl')
    const backend = { cwd, sessionPath }
    const other = { cwd: resolve('/fixture/other'), sessionPath }
    const target = { cwd, sessionPath, sessionId: 'saved' }
    const candidates = vi.fn(() => [other, backend])
    const available = vi.fn(() => true)

    expect(selectExistingNativeBackend({ cwd, sessionPath: null, sessionId: null }, candidates, available)).toBeNull()
    expect(candidates).not.toHaveBeenCalled()
    expect(selectExistingNativeBackend(target, candidates, available)).toBe(backend)
    expect(available).toHaveBeenCalledExactlyOnceWith(backend)
    available.mockClear()
    candidates.mockReturnValueOnce([backend, { ...backend }])
    expect(() => selectExistingNativeBackend(target, candidates, available)).toThrow('Native conversation backend is retired')
    expect(available).not.toHaveBeenCalled()
  })
})

describe('ordinary SDK history source', () => {
  const path = '/fixture/old-format.jsonl'
  const stamp = { dev: 1n, ino: 2n, size: 3n, mtimeNs: 4n, ctimeNs: 5n }
  const makeBridge = () => Object.assign(Object.create(AgentBridge.prototype), {
    sessionManagers: new Map(), sessionManagerSignatures: new Map(), sessionSourceStats: new Map()
  }) as AgentBridge

  it('checks before stat and after its await, and a retired waiter does not open or derail the live waiter', async () => {
    io.stat.mockReset()
    io.statSync.mockReset().mockReturnValue(stamp)
    const bridge = makeBridge()
    const original = user()
    const ancestry = [original]
    const manager = { getSessionFile: () => path, getHeader: () => ({ id: 'session' }),
      getEntries: vi.fn(() => [...ancestry]), getBranch: vi.fn(() => [...ancestry]),
      buildContextEntries: vi.fn(() => [...ancestry]), getEntryCount: () => ancestry.length,
      getLeafId: () => ancestry.at(-1)!.id }
    const open = vi.spyOn(SessionManager, 'open').mockReturnValue(manager as unknown as SessionManager)
    let finishStat!: (value: typeof stamp) => void
    io.stat.mockImplementationOnce(() => new Promise(resolve => { finishStat = resolve }))
    try {
      const rejected = () => { throw new Error('selection retired') }
      await expect(bridge.getSessionHistorySnapshot(path, rejected)).rejects.toThrow('selection retired')
      expect(io.stat).not.toHaveBeenCalled()

      // A warm source waits for its ordinary freshness stat.
      ;(bridge as unknown as { sessionManagers: Map<string, SessionManager> }).sessionManagers.set(path, manager as unknown as SessionManager)
      let selected = true
      const a = bridge.getSessionHistorySnapshot(path, () => { if (!selected) rejected() })
      const b = bridge.getSessionHistorySnapshot(path, () => {})
      expect(io.stat).toHaveBeenCalledOnce()
      selected = false
      finishStat(stamp)
      await expect(a).rejects.toThrow('selection retired')
      const snapshot = await b
      expect(open).toHaveBeenCalledOnce()
      expect(open).toHaveBeenCalledWith(path)
      expect(snapshot).toMatchObject({ sessionId: 'session', leafId: 'user', immutableEntries: true })
      expect(snapshot.branch[0]).toBe(original)
      expect(snapshot.entries[1]).toBe(original)
      expect(snapshot.contextEntries[0]).toBe(original)

      io.stat.mockResolvedValue(stamp)
      expect(await bridge.getSessionHistorySnapshot(path)).toBe(snapshot)
      expect(io.stat).toHaveBeenCalledTimes(2)
      expect(io.statSync).toHaveBeenCalledOnce()
      expect(manager.getEntries).toHaveBeenCalledOnce()
      expect(manager.getBranch).toHaveBeenCalledOnce()
      expect(manager.buildContextEntries).toHaveBeenCalledOnce()
      ancestry.push(user('append', 'user'))
      const appendedStamp = { ...stamp, size: 7n }
      io.stat.mockResolvedValue(appendedStamp)
      io.statSync.mockReturnValue(appendedStamp)
      expect((await bridge.getSessionHistorySnapshot(path)).branch).toHaveLength(2)
      expect(snapshot.branch).toEqual([original])
      expect(snapshot.contextEntries).toEqual([original])
    } finally { open.mockRestore(); io.stat.mockReset(); io.statSync.mockReset() }
  })

  it.each([1, 2])('shares the successful v%s migration snapshot and stays warm', async version => {
    const fs = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
    const sync = await vi.importActual<typeof import('node:fs')>('node:fs')
    const cwd = await mkdtemp(join(tmpdir(), 'pion-v1-history-'))
    const file = join(cwd, 'session.jsonl')
    const timestamp = '2026-01-01T00:00:00.000Z'
    const open = vi.spyOn(SessionManager, 'open')
    const bridge = makeBridge()
    io.stat.mockReset().mockImplementation(fs.stat)
    io.statSync.mockReset().mockImplementation(sync.statSync)
    try {
      await writeFile(file, [{ type: 'session', version, id: `v${version}`, cwd, timestamp },
        version === 1 ? { type: 'message', timestamp, message: { role: 'user', content: 'legacy fixture', timestamp: 10 } }
          : entry('v2-entry', null, { type: 'message', message: { role: 'hookMessage', hookType: 'fixture', display: true, content: 'legacy' } })]
        .map(value => JSON.stringify(value)).join('\n') + '\n')
      const first = bridge.getSessionHistorySnapshot(file)
      const second = bridge.getSessionHistorySnapshot(file)
      const snapshot = await first
      expect(await second).toBe(snapshot)
      expect(io.stat).not.toHaveBeenCalled()
      expect(io.statSync).toHaveBeenCalledOnce()
      const saved = (await readFile(file, 'utf8')).trimEnd().split('\n').map(line => JSON.parse(line))
      expect(saved[0].version).toBe(CURRENT_SESSION_VERSION)
      expect(saved[1].id).toBe(snapshot.leafId)
      expect(snapshot.contextEntries[0]).toBe(snapshot.branch[0])
      expect(saved[1].message.role).toBe(version === 1 ? 'user' : 'custom')
      const migrated = await bridge.getSessionHistorySnapshot(file)
      expect(migrated.leafId).toBe(snapshot.leafId)
      expect(migrated).toBe(snapshot)
      expect(await bridge.getSessionHistorySnapshot(file)).toBe(migrated)
      expect(io.stat).toHaveBeenCalledTimes(2)
      expect(io.statSync).toHaveBeenCalledOnce()
      expect(open).toHaveBeenCalledOnce()
    } finally { open.mockRestore(); io.stat.mockReset(); io.statSync.mockReset(); await rm(cwd, { recursive: true, force: true }) }
  })

  it('captures Pi context membership with the full branch before the real manager changes leaf', async () => {
    const fs = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
    const cwd = await mkdtemp(join(tmpdir(), 'pion-compacted-history-'))
    const file = join(cwd, 'session.jsonl')
    const bridge = makeBridge()
    const bridgeCache = bridge as unknown as { sessionManagers: Map<string, SessionManager> }
    const sync = await vi.importActual<typeof import('node:fs')>('node:fs')
    io.statSync.mockReset().mockImplementation(sync.statSync)
    const build = vi.spyOn(SessionManager.prototype, 'buildContextEntries')
    const branch = vi.spyOn(SessionManager.prototype, 'getBranch')
    io.stat.mockReset().mockImplementation(fs.stat)
    const old = user('old')
    const kept = user('kept', 'old')
    const retainedSystem = entry('system', 'kept', { type: 'message', message: { role: 'system', content: 'system', timestamp: 15 } })
    const summary = entry('compact', retainedSystem.id, { type: 'compaction', firstKeptEntryId: kept.id, summary: 'compressed', tokensBefore: 100 })
    const edit = entry('edit', summary.id, { type: 'context_edit', targetId: kept.id, replacement: { content: 'model only' } })
    const tail = user('tail', edit.id)
    try {
      await writeFile(file, [{ type: 'session', version: CURRENT_SESSION_VERSION, id: 'compacted', cwd, timestamp: old.timestamp },
        old, user('other-branch', old.id), kept, retainedSystem, summary, edit, tail]
        .map(value => JSON.stringify(value)).join('\n') + '\n')
      // The legacy index/selection and SDK history can share the same branch list.
      expect((await bridge.getHistoryIndex(file))?.leafId).toBe('tail')
      const snapshot = await bridge.getSessionHistorySnapshot(file)
      const manager = bridgeCache.sessionManagers.get(file)!
      expect(branch).toHaveBeenCalledOnce()
      expect(build).toHaveBeenCalledOnce()
      expect(Object.getPrototypeOf(build.mock.contexts[0])).toBe(manager)
      expect(snapshot.branch.map(row => row.id)).toEqual(['old', 'kept', 'system', 'compact', 'edit', 'tail'])
      expect(snapshot.contextEntries.map(row => row.id)).toEqual(['compact', 'kept', 'edit', 'tail'])
      expect(snapshot.contextEntries[1]).toBe(snapshot.branch[1])
      expect(Object.isFrozen(snapshot.contextEntries[1])).toBe(false)
      expect(snapshot.contextEntries[1]).toMatchObject({ message: { content: 'same' } })
      expect(manager.buildSessionProjection().entries.find(({ sourceEntry }) => sourceEntry.id === 'kept')?.messages[0])
        .toMatchObject({ content: 'model only' })

      manager.resetLeaf()
      const empty = await bridge.getSessionHistorySnapshot(file)
      expect(empty).toMatchObject({ leafId: null, branch: [], contextEntries: [] })
      manager.branch(old.id)
      const moved = await bridge.getSessionHistorySnapshot(file)
      expect(moved.contextEntries.map(row => row.id)).toEqual(['old'])
      expect(moved.sourceRevision).not.toBe(snapshot.sourceRevision)
      expect(snapshot.leafId).toBe('tail')
      expect(snapshot.contextEntries.map(row => row.id)).toEqual(['compact', 'kept', 'edit', 'tail'])
      expect(snapshot.branch.at(-1)?.id).toBe('tail')
    } finally { build.mockRestore(); branch.mockRestore(); io.stat.mockReset(); await rm(cwd, { recursive: true, force: true }) }
  })

  it.each(['before-stat-return', 'after-open'])('does not reinstall deleted source membership (%s)', async timing => {
    const bridge = makeBridge()
    const internals = bridge as unknown as { forgetRemovedSessionSource(path: string): void;
      sessionManagers: Map<string, SessionManager>; branchMemberships?: WeakMap<SessionManager, unknown> }
    const open = vi.spyOn(SessionManager, 'open').mockReturnValue({ getSessionFile: () => path } as SessionManager)
    let finishStat!: (value: typeof stamp) => void
    io.stat.mockReset().mockImplementationOnce(() => new Promise(resolve => { finishStat = resolve }))
    io.statSync.mockReset().mockReturnValue(stamp)
    internals.sessionManagers.set(path, {} as SessionManager)
    try {
      const pending = bridge.getSessionHistorySnapshot(path)
      if (timing === 'before-stat-return') internals.forgetRemovedSessionSource(path)
      finishStat(stamp)
      if (timing === 'after-open') queueMicrotask(() => internals.forgetRemovedSessionSource(path))
      await expect(pending).rejects.toThrow()
      expect(open).toHaveBeenCalledTimes(timing === 'after-open' ? 1 : 0)
      expect(internals.sessionManagers.has(path)).toBe(false)
      expect(internals.branchMemberships).toBeUndefined()
    } finally { open.mockRestore(); io.stat.mockReset() }
  })

  it('refreshes a successful cached open after a later external append', async () => {
    const bridge = makeBridge()
    const makeManager = (rows: SessionEntry[]) => ({ getSessionFile: () => path, getHeader: () => ({ id: 'session' }),
      getEntries: () => [...rows], getBranch: () => [...rows], buildContextEntries: () => [...rows],
      getEntryCount: () => rows.length, getLeafId: () => rows.at(-1)!.id }) as unknown as SessionManager
    const before = makeManager([user()])
    const after = makeManager([user(), user('appended', 'user')])
    io.stat.mockReset().mockResolvedValue(stamp)
    const grown = { ...stamp, size: stamp.size + 100n, mtimeNs: stamp.mtimeNs + 1n }
    io.statSync.mockReset().mockReturnValue(stamp)
    const open = vi.spyOn(SessionManager, 'open').mockReturnValue(after).mockReturnValueOnce(before)
    try {
      const first = await bridge.getSessionHistorySnapshot(path)
      io.stat.mockResolvedValue(grown)
      io.statSync.mockReturnValue(grown)
      const second = await bridge.getSessionHistorySnapshot(path)
      expect([first.leafId, second.leafId]).toEqual(['user', 'appended'])
      expect(second.sourceRevision).not.toBe(first.sourceRevision)
      expect(await bridge.getSessionHistorySnapshot(path)).toBe(second)
      expect(open).toHaveBeenCalledTimes(2)
      expect(io.statSync).toHaveBeenCalledTimes(2)
    } finally { open.mockRestore(); io.stat.mockReset(); io.statSync.mockReset() }
  })

  it('releases the deleted archive membership while keeping unrelated membership warm', async () => {
    const fs = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
    const cwd = await mkdtemp(join(tmpdir(), 'pion-deleted-history-'))
    const a = join(cwd, 'a.jsonl'), b = join(cwd, 'b.jsonl')
    const bridge = makeBridge()
    Object.assign(bridge, {
      backendPool: new Map(), backendKeysBySessionPath: new Map(),
      unreadSessionPaths: new Set(), pushSubagentSessions: vi.fn(), pushSessionInfo: vi.fn(), refreshSidebarSessions: vi.fn()
    })
    const caches = bridge as unknown as {
      sessionManagers: Map<string, SessionManager>; sessionManagerSignatures: Map<string, string>
      branchMemberships: WeakMap<SessionManager, unknown>
    }
    const open = vi.spyOn(SessionManager, 'open')
    const branch = vi.spyOn(SessionManager.prototype, 'getBranch')
    const context = vi.spyOn(SessionManager.prototype, 'buildContextEntries')
    io.stat.mockReset().mockImplementation(fs.stat)
    const sync = await vi.importActual<typeof import('node:fs')>('node:fs')
    io.statSync.mockReset().mockImplementation(sync.statSync)
    const save = (path: string, id: string) => writeFile(path, [
      { type: 'session', version: CURRENT_SESSION_VERSION, cwd, id, timestamp: user().timestamp }, user(id)
    ].map(value => JSON.stringify(value)).join('\n') + '\n')
    try {
      await save(a, 'A')
      await save(b, 'B')
      const aSnapshot = await bridge.getSessionHistorySnapshot(a)
      const aManager = caches.sessionManagers.get(a)!
      const bSnapshot = await bridge.getSessionHistorySnapshot(b)
      const bManager = caches.sessionManagers.get(b)!
      // Both activation/index reads and history reads return to A without
      // rebuilding its SDK branch or Pi context.
      expect((await bridge.getHistoryIndex(a))?.leafId).toBe(aSnapshot.leafId)
      expect(await bridge.getSessionHistorySnapshot(a)).toBe(aSnapshot)
      expect(await bridge.getSessionHistorySnapshot(b)).toBe(bSnapshot)
      expect(branch).toHaveBeenCalledTimes(2)
      expect(context).toHaveBeenCalledTimes(2)
      expect(caches.branchMemberships.has(aManager)).toBe(true)
      await bridge.deleteSession(a)
      expect(caches.sessionManagers.has(a)).toBe(false)
      expect(caches.sessionManagerSignatures.has(a)).toBe(false)
      expect(caches.branchMemberships.has(aManager)).toBe(false)
      await expect(fs.stat(a)).rejects.toMatchObject({ code: 'ENOENT' })

      await save(a, 'A2')
      expect((await bridge.getSessionHistorySnapshot(a)).sessionId).toBe('A2')
      await bridge.deleteSession(a)
      expect(caches.sessionManagers.get(b)).toBe(bManager)
      expect(await bridge.getSessionHistorySnapshot(b)).toBe(bSnapshot)
      expect(open).toHaveBeenCalledTimes(3)
      expect(io.statSync).toHaveBeenCalledTimes(3)
    } finally {
      branch.mockRestore(); context.mockRestore(); open.mockRestore(); io.stat.mockReset(); io.statSync.mockReset()
      await rm(cwd, { recursive: true, force: true })
    }
  })

  it('rechecks after manager acquisition, before capturing SDK membership', async () => {
    io.stat.mockReset().mockResolvedValue(stamp)
    io.statSync.mockReset().mockReturnValue(stamp)
    const bridge = makeBridge()
    let live = true
    const getBranch = vi.fn()
    const open = vi.spyOn(SessionManager, 'open').mockImplementation(() => {
      queueMicrotask(() => { live = false })
      return { getSessionFile: () => path, getBranch } as unknown as SessionManager
    })
    try {
      await expect(bridge.getSessionHistorySnapshot(path, () => { if (!live) throw new Error('selection retired') }))
        .rejects.toThrow('selection retired')
      expect(open).toHaveBeenCalledOnce()
      expect(getBranch).not.toHaveBeenCalled()
    } finally { open.mockRestore(); io.stat.mockReset(); io.statSync.mockReset() }
  })
})

describe('main history timing projection', () => {
  it('preserves SDK event/queue envelopes and identities while stripping structured results only at live/history display boundaries', async () => {
    const result = { content: [{ type: 'text', text: 'preview' }], details: { result: { applicationField: 'kept' } },
      structuredContent: { sdkOnly: 'programmatic' }, externalPayload: 'unbounded-secret' }
    const assistant = entry('assistant', 'user', { type: 'message', message: { role: 'assistant',
      content: [{ type: 'toolCall', id: 'call', name: 'mcp__server_tool', arguments: {} }] } })
    const wire = entry('tool', 'assistant', { type: 'message', message: { role: 'toolResult', toolName: 'mcp__server_tool',
      toolCallId: 'call', ...result } })
    const h = harness([user(), assistant, wire], wire.id)
    for (const value of [(await h.bridge.getEntries())?.entries[2], (await h.bridge.getEntriesPage(undefined, 10))?.toolResults[0],
      projectAgentDisplay({ type: 'tool_execution_end', result, preserved: 'root-field' }),
      projectAgentDisplay({ type: 'tool_execution_update', partialResult: result })]) {
      expect(JSON.stringify(value)).not.toContain('programmatic')
      expect(JSON.stringify(value)).toContain('externalPayload')
    }
    expect(projectAgentDisplay).toBe(displayProjection)
    const projected = projectAgentDisplay({ type: 'tool_execution_end', result, preserved: 'root-field', parentToolCallId: 'root' })
    expect(projected).toMatchObject({ preserved: 'root-field', parentToolCallId: 'root' })
    expect(projected.result.details).toEqual(result.details)
    const queue = { type: 'queue_update', followUpMessages: ['same', 'same'], followUpRunIds: ['first', 'second'],
      steeringMessages: ['steering'], futureSdkField: { preserved: true } }
    expect(projectAgentDisplay(queue)).toEqual(queue)
    const message = { role: 'user', content: 'question', _pionLiveMessageId: 'actual-live-id', futureSdkField: 'kept' }
    expect(projectAgentDisplay({ type: 'entry_appended', preserved: 'entry-field', entry: {
      type: 'message', id: 'actual-entry', parentId: 'actual-parent', message
    } })).toEqual({ type: 'entry_appended', preserved: 'entry-field', entry: {
      type: 'message', id: 'actual-entry', parentId: 'actual-parent', message
    } })
    expect(result.structuredContent).toEqual({ sdkOnly: 'programmatic' })
    expect(projectAgentDisplay({ type: 'tool_execution_end', result: { details: { huge: 'x'.repeat(1024 * 1024 + 1) } } })
      .result.details.huge).toContain('显示已省略')
  })

  it.each([
    { count: 2732, part: { type: 'text', text: 'visible' } },
    { count: 2, part: { type: 'toolCall', arguments: { values: Array(4096).fill('argument') }, id: 'call', name: 'read' } }
  ])('keeps budget-exhausted $part.type content valid in live and history displays', async ({ count, part }) => {
    const original: WireMessage = { role: 'assistant', content: Array(count).fill(part) }
    const h = harness([entry('assistant', null, { type: 'message', message: original })], 'assistant')
    for (const message of [(await h.bridge.getEntries())!.entries[0].message!,
      projectAgentDisplay({ type: 'message_end', message: original }).message]) {
      expect(() => { messageText(message); messageToolCalls(message) }).not.toThrow()
      const parts = message.content as unknown[]
      expect(parts.length).toBeGreaterThan(0)
      expect(parts.length).toBeLessThan(count)
      expect(parts).toEqual(Array(parts.length).fill(part))
    }
    expect(original.content).toHaveLength(count)
  })

  it('marks only text/thinking actually lost in the same message projection, keeping empty finals authoritative', async () => {
    const calls = Array.from({ length: 2 }, (_, index) => ({ type: 'toolCall', id: `call-${index}`, name: 'read',
      arguments: { values: Array(4096).fill('argument') } }))
    for (const [content, lost] of [
      [[{ type: 'text', text: '' }, { type: 'thinking', thinking: '' }, ...calls], []],
      [[{ type: 'text', text: 'kept' }, { type: 'thinking', text: 'kept thinking' }], []],
      [[{ type: 'thinking', text: 'kept thinking' }, ...calls, { type: 'text', text: 'tail' }], ['text']],
      [[{ type: 'text', text: 'kept' }, ...calls, { type: 'thinking', thinking: 'tail thinking' }], ['thinking']]
    ] as const) {
      const original: WireMessage = { role: 'assistant', content: [...content], details: { huge: 'x'.repeat(1024 * 1024 + 1) } }
      const h = harness([entry('assistant', null, { type: 'message', message: original })], 'assistant')
      for (const message of [(await h.bridge.getEntries())!.entries[0].message!,
        projectAgentDisplay({ type: 'message_end', message: original }).message]) {
        expect(message._pionLiveTruncatedFields).toEqual([...lost, 'error', 'diff', 'outputText', 'subagentBatch'])
      }
      expect(original).not.toHaveProperty('_pionLiveTruncatedFields')
    }
  })

  it('projects full-branch receipts across page bounds and an omitted metadata tail, keeping the original tree and tool results', async () => {
    const original = user()
    const assistant = entry('assistant', 'user', { type: 'message', message: { role: 'assistant', timestamp: 11,
      content: [{ type: 'toolCall', id: 'call', name: 'read', arguments: {} }] } })
    const tool = entry('tool', 'assistant', { type: 'message', message: { role: 'toolResult', toolCallId: 'call', content: 'done' } })
    const abandoned = user('abandoned', 'user')
    const abandonedReceipt = receipt('abandoned-receipt', 'abandoned', { userEntryId: 'abandoned', inputId: 'discarded' })
    const selectedReceipt = receipt('selected-receipt', 'tool')
    const tree = [original, abandoned, abandonedReceipt, assistant, tool, selectedReceipt]
    const { bridge, getState } = harness(tree, selectedReceipt.id)
    const page = await bridge.getEntriesPage(1, 1)
    expect(page?.entries[0].message?._pionTurnTiming).toEqual(timing)
    const latest = await bridge.getEntriesPage(undefined, 10)
    expect(latest).toMatchObject({ start: 0, end: 4, total: 4 })
    expect(latest?.entries.map((value) => value.id)).toEqual(['user', 'assistant'])
    expect(latest?.entries[0].message?._pionTurnTiming).toEqual(timing)
    expect(latest?.toolResults.map((value) => value.id)).toEqual(['tool'])
    expect(latest?.toolResults[0].message?._pionTurnTiming).toBeUndefined()
    const full = await bridge.getEntries()
    expect(full?.entries.map((value) => value.id)).toEqual(tree.map((value) => value.id))
    expect(full?.leafId).toBe(selectedReceipt.id)
    expect(full?.entries.find((value) => value.id === 'abandoned')?.message?._pionTurnTiming).toBeUndefined()
    expect((original as unknown as { message: object }).message).not.toHaveProperty('_pionTurnTiming')
    expect(toWireEntry(tool, timing).message?._pionTurnTiming).toBeUndefined()
    expect(getState).not.toHaveBeenCalled()
    const incomplete = await harness(tree, 'missing-leaf').bridge.getEntries()
    expect(incomplete?.leafId).toBe('missing-leaf')
    expect(incomplete?.entries.map((value) => value.id)).toEqual(tree.map((value) => value.id))
    expect(incomplete?.entries[0].message?._pionTurnTiming).toBeUndefined()
  })

  it('uses only the selected ancestry, including branches with no receipt', () => {
    const tree = [user(), receipt(), user('selected', 'user')]
    expect(sessionTurnTimings(sessionBranch(tree, 'selected')).size).toBe(0)
    expect(sessionTurnTimings(sessionBranch(tree, 'receipt')).get('user')).toEqual(timing)
  })

  it('keeps wrong clocks, conflicting records, input reuse and ambiguous entry ids unknown', () => {
    const cases = [
      [user('user', null, '10'), receipt()],
      [user(), receipt('wrong-clock', 'user', { startedAt: 11, durationMs: 19 })],
      [user(), receipt(), receipt('conflict', 'receipt', { finishedAt: 31, durationMs: 21 })],
      [user(), receipt(), receipt('source-conflict', 'receipt', { inputId: 'different' })],
      [user(), receipt(), user('other', 'receipt'), receipt('reused', 'other', { userEntryId: 'other' })],
      [user(), user('user', 'user'), receipt()],
      [receipt('before-user'), user('user', 'before-user')]
    ]
    for (const branch of cases) expect(sessionTurnTimings(branch).size).toBe(0)
    const same = [user(), receipt(), receipt('same-record', 'receipt')]
    expect(sessionTurnTimings(same).get('user')).toEqual(timing)
    for (const branch of [...cases, same]) {
      expect(finishHistory(scanHistoryBranch(branch)).timings).toEqual(sessionTurnTimings(branch, true))
    }
  })
})
