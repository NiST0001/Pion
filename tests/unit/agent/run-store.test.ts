import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { RunOperation } from '../../../src/shared/operations'
import { EMPTY_TOKEN_USAGE, RunStore } from '../../../src/main/run-store'

const roots: string[] = []

afterEach(async () => {
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

function operation(overrides: Partial<RunOperation> = {}): RunOperation {
  return {
    id: 'run-1',
    cwd: '/tmp/project',
    kind: 'prompt',
    state: 'dispatching',
    createdAt: 100,
    prompt: { message: 'test', images: [] },
    promptPreview: 'test',
    usage: { ...EMPTY_TOKEN_USAGE },
    tools: [],
    compactions: [],
    revision: 0,
    ...overrides
  }
}

describe('RunStore standalone SDK usage', () => {
  const source = { cwd: '/tmp/project', sessionPath: '/tmp/session.jsonl', backendId: 'backend-1' }
  const event = (id: string, at = 200) => ({ type: 'entry_appended', entry: {
    type: 'usage', kind: 'cache_warm', id, timestamp: new Date(at).toISOString(),
    provider: 'provider', model: 'model', usage: { input: 2, cacheRead: 8, totalTokens: 10, cost: { total: 0.25 } }
  } })
  const billedRun = (overrides: Partial<RunOperation> = {}) => operation({
    sessionPath: source.sessionPath, usageBackendId: source.backendId, provider: 'provider', modelId: 'model',
    state: 'completed', dispatchedAt: 100, ...overrides
  })

  it('totals known execution time, excluding queue waits, other sessions and restart gaps', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-metrics-')); roots.push(root)
    const store = new RunStore(join(root, 'runs.json')); await store.load()
    try {
      const add = (id: string, run: Partial<RunOperation>) => store.create(billedRun({ id, sessionId: 's', ...run }))
      add('done', { agentStartedAt: 300, agentEndedAt: 1300, settledAt: 1700 })
      add('old', { settledAt: 250, usageBackendId: 'old' })
      add('other', { sessionId: 'other', settledAt: 8000 })
      add('queue', { state: 'queued', dispatchedAt: undefined })
      add('crash', { state: 'interrupted', interruptedAt: 99999 })
      add('live', { state: 'running', dispatchedAt: 1800, agentStartedAt: 2000 })
      const read = (backend = source.backendId) => store.metrics(source.cwd, source.sessionPath, 's', backend)
      expect(read()).toMatchObject({ count: 4, timedCount: 3, finishedDurationMs: 1150, runningSince: 2000 })
      expect(read('replacement')?.runningSince).toBeUndefined()
      add('steer', { state: 'running', dispatchedAt: 2600, agentStartedAt: 2600 })
      expect(read()).toMatchObject({ runningSince: 2600, totalRunningSince: 2000, timedCount: 4, finishedDurationMs: 1150 })
      store.update('live', run => { run.state = 'ending'; run.agentEndedAt = 3500 })
      store.update('steer', run => { run.state = 'completed'; run.settledAt = 3500 })
      expect(read()).toMatchObject({ durationMs: 1500, timedCount: 4, finishedDurationMs: 2650 })
      expect(read()?.totalRunningSince).toBeUndefined()
    } finally { await store.shutdown() }
  })

  it('projects only dispatched usage for this session, and only live-backend context', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-metrics-')); roots.push(root)
    const store = new RunStore(join(root, 'runs.json')); await store.load()
    try {
      const usage = { ...EMPTY_TOKEN_USAGE, input: 17, total: 17 }
      store.create(billedRun({ sessionId: 's', state: 'running', liveUsage: usage, contextTokens: 17, contextWindow: 50 }))
      store.create(billedRun({ id: 'old', sessionId: 's', usage, usageBackendId: 'old' }))
      store.create(billedRun({ id: 'foreign', sessionId: 'other', usage }))
      store.create(billedRun({ id: 'queued', sessionId: 's', state: 'queued', usage }))
      const read = (id: string) => store.metrics(source.cwd, source.sessionPath, 's', id)
      expect(read(source.backendId)).toMatchObject({ current: { input: 17 }, total: { input: 34 }, used: 17, count: 2 })
      expect(read(source.backendId)).not.toHaveProperty('prompt')
      expect(read('replacement')?.used).toBeUndefined()
      store.update('run-1', run => { run.contextTokens = undefined; run.contextUsagePending = true })
      expect(read(source.backendId)).toMatchObject({ pending: true })
    } finally { await store.shutdown() }
  })

  it('accounts active and idle entries without changing compacted context, and persists deduplication', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-usage-')); roots.push(root)
    const file = join(root, 'runs.json')
    const store = new RunStore(file); await store.load()
    store.create(billedRun({ state: 'running', liveUsage: { ...EMPTY_TOKEN_USAGE, input: 77 }, contextTokens: 77, contextPressure: 0.7, contextUsagePending: true }))
    expect(store.recordUsageEntry(source, event('active'))?.usage.costUsd).toBe(0.25)
    store.update('run-1', (run) => { run.state = 'completed' })
    store.create(billedRun({ id: 'queue', state: 'queued', dispatchedAt: undefined, createdAt: 300 }))
    expect(store.recordUsageEntry(source, event('idle'))?.id).toBe('run-1')
    expect(store.recordUsageEntry(source, event('idle'))).toBeNull()
    expect(store.get('run-1')).toMatchObject({ usage: { costUsd: 0.5 }, liveUsage: { input: 77 }, contextTokens: 77, contextPressure: 0.7, contextUsagePending: true })
    await store.flush()
    const restored = new RunStore(file); await restored.load()
    expect(restored.recordUsageEntry(source, event('active'))).toBeNull()
    expect(restored.get('run-1')?.usage.costUsd).toBe(0.5)
    await restored.flush()
  })

  it('uses entry time and backend/session/model identity, never a new queue or undispatched failure', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-usage-')); roots.push(root)
    const store = new RunStore(join(root, 'runs.json')); await store.load()
    store.create(billedRun())
    store.create(billedRun({ id: 'new', dispatchedAt: 300 }))
    store.create(billedRun({ id: 'failed-before-dispatch', state: 'failed', dispatchedAt: undefined, createdAt: 400 }))
    store.create(billedRun({ id: 'other-backend', usageBackendId: 'backend-2', dispatchedAt: 150 }))
    expect(store.recordUsageEntry(source, event('old', 250))?.id).toBe('run-1')
    expect(store.recordUsageEntry(source, event('new', 350))?.id).toBe('new')
    expect(store.recordUsageEntry({ ...source, backendId: 'backend-2' }, event('late-backend', 350))?.id).toBe('other-backend')
    expect(store.recordUsageEntry(source, event('before', 50))).toBeNull()
    expect(store.recordUsageEntry({ ...source, sessionPath: '/tmp/other.jsonl' }, event('other'))).toBeNull()
    const mismatch = event('model'); mismatch.entry.model = 'different'; mismatch.entry.kind = 'other'
    expect(store.recordUsageEntry(source, mismatch)).toBeNull()
    const warmedAlias = event('warming-alias', 350); warmedAlias.entry.model = 'model-dated-server-alias'
    expect(store.recordUsageEntry(source, warmedAlias)?.id).toBe('new')
    const wrongProvider = event('provider'); wrongProvider.entry.provider = 'other-provider'
    expect(store.recordUsageEntry(source, wrongProvider)).toBeNull()
    await store.flush()
  })

  it.each([null, {}, [null, {}, { key: 'broken', at: 'invalid' }]])('keeps valid runs when optional usage receipts are malformed (%j)', async (usageReceipts) => {
    const root = await mkdtemp(join(tmpdir(), 'pion-usage-')); roots.push(root)
    const file = join(root, 'runs.json')
    await writeFile(file, JSON.stringify({ version: 1, runs: [billedRun()], usageReceipts, usageReplayFloor: 'invalid' }))
    const store = new RunStore(file); await store.load()
    expect(store.get('run-1')?.state).toBe('completed')
    expect(store.recordUsageEntry(source, event('valid'))?.usage.costUsd).toBe(0.25)
    await store.flush()
  })

  it('keeps no-run usage outside the window and cannot adopt it on future dispatch', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-usage-')); roots.push(root)
    const store = new RunStore(join(root, 'runs.json')); await store.load()
    expect(store.recordUsageEntry(source, event('external'))).toBeNull()
    expect(store.list()).toEqual([])
    store.create(billedRun())
    expect(store.recordUsageEntry(source, event('external'))).toBeNull()
    expect(store.get('run-1')?.usage.costUsd).toBe(0)
    await store.flush()
  })

  it('retains exact receipts beyond 2048, including late and equal-time entries across restart', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-usage-')); roots.push(root)
    const file = join(root, 'runs.json')
    const store = new RunStore(file); await store.load(); store.create(billedRun())
    for (let i = 0; i < 2049; i++) store.recordUsageEntry(source, event(`entry-${i}`, 200 + i))
    await store.shutdown()
    const restored = new RunStore(file); await restored.load()
    expect(restored.recordUsageEntry(source, event('entry-0'))).toBeNull()
    expect(restored.recordUsageEntry(source, event('late', 150))?.usage.costUsd).toBe(2050 * 0.25)
    expect(restored.recordUsageEntry(source, event('same-time'))?.usage.costUsd).toBe(2051 * 0.25)
    expect(restored.recordUsageEntry(source, event('late', 150))).toBeNull()
    await restored.shutdown()
  })

  it('keeps the old replay floor for IDs already lost by a previous writer', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-usage-')); roots.push(root)
    const file = join(root, 'runs.json')
    await writeFile(file, JSON.stringify({ version: 1, runs: [billedRun()], usageReplayFloor: 200 }))
    const store = new RunStore(file); await store.load()
    expect(store.recordUsageEntry(source, event('unknown'))).toBeNull()
    expect(store.recordUsageEntry(source, event('fresh', 201))?.usage.costUsd).toBe(0.25)
    await store.shutdown()
    expect(JSON.parse(await readFile(file, 'utf8')).usageReplayFloor).toBe(200)
  })

  it('drops a failed read’s queued prefix and receipt state before adopting a repaired ledger', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-usage-')); roots.push(root)
    const file = join(root, 'runs.json')
    const key = JSON.stringify([resolve(source.sessionPath), 'valid'])
    await writeFile(file, JSON.stringify({ version: 1, runs: [billedRun({ id: 'stale', state: 'queued' }), null],
      usageReceipts: [{ key, at: 200 }], usageReplayFloor: 150 }))
    const store = new RunStore(file)
    await expect(store.load()).rejects.toThrow()
    expect(store.get('stale')).toBeNull()
    await writeFile(file, JSON.stringify({ version: 1, runs: [billedRun()] }))
    await store.load()
    expect(store.queuedRuns(source.cwd, source.sessionPath)).toEqual([])
    expect(store.recordUsageEntry(source, event('valid'))?.usage.costUsd).toBe(0.25)
    await store.shutdown()
  })
})

describe('RunStore', () => {
  it('signals native changes without snapshots and isolates stored, returned and observed runs', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-signals-')); roots.push(root)
    const store = new RunStore(join(root, 'runs.json'))
    await store.load()
    const run = store.create(operation())
    const signal = vi.fn()
    const off = store.onInvalidated(signal)
    const clones = vi.spyOn(globalThis, 'structuredClone')
    let retained!: RunOperation
    try {
      store.update(run.id, edit => { retained = edit; edit.state = 'running' }, 'discard')
      expect(clones).toHaveBeenCalledTimes(2)
      expect(signal.mock.calls).toEqual([[]])
    } finally { clones.mockRestore(); off() }
    retained.state = 'interrupted'
    expect(store.get(run.id)?.state).toBe('running')
    const unsubscribe = store.onChanged(snapshot => { snapshot.state = 'interrupted' })
    const result = store.update(run.id, edit => { edit.state = 'completed' })!
    expect(result.state).toBe('completed')
    result.state = 'interrupted'
    expect(store.get(run.id)?.state).toBe('completed')
    expect(signal).toHaveBeenCalledTimes(1)
    unsubscribe()
    await store.shutdown()
  })

  it('preserves malformed source bytes until an explicit load succeeds after repair', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-runs-')); roots.push(root)
    const file = join(root, 'runs.json')
    const bytes = Buffer.from('{ damaged source\n')
    await writeFile(file, bytes)
    const store = new RunStore(file)
    await expect(store.load()).rejects.toThrow()
    expect(() => store.create(operation())).toThrow()
    await expect(store.flush()).resolves.toBeUndefined()
    expect(await readFile(file)).toEqual(bytes)
    const repaired = JSON.stringify({ version: 1, runs: [operation({ state: 'completed' })] })
    await writeFile(file, repaired)
    await store.load()
    expect(store.get('run-1')?.state).toBe('completed')
    expect(await readFile(file, 'utf8')).toBe(repaired)
    store.update('run-1', item => { item.promptPreview = 'explicit edit' })
    await store.flush()
    expect(JSON.parse(await readFile(file, 'utf8')).runs[0].promptPreview).toBe('explicit edit')
    await store.shutdown()
  })

  it.each([
    [{ cwd: resolve('/tmp/project'), sessionPath: resolve('/tmp/session.jsonl'), pause: { paused: true, revision: 9, pausedRunId: 'queued' } }],
    [null, {}, { cwd: resolve('/tmp/project'), pause: { paused: 'invalid', revision: -1 } }],
    { malformed: true }
  ])('ignores legacy queuePauses while preserving runs and original queue identities (%j)', async (queuePauses) => {
    const root = await mkdtemp(join(tmpdir(), 'pion-runs-'))
    roots.push(root)
    const file = join(root, 'runs.json')
    const cwd = resolve('/tmp/project')
    const sessionPath = resolve('/tmp/session.jsonl')
    const images = [{ type: 'image' as const, data: 'first', mimeType: 'image/png' },
      { type: 'image' as const, data: 'second', mimeType: 'image/jpeg' }]
    const originalRuns = [
      operation({ id: 'done', cwd, sessionPath, state: 'completed', recoveredFromRunId: 'previous-run',
        usage: { ...EMPTY_TOKEN_USAGE, total: 42 }, tools: [{ toolCallId: 'tool-1', name: 'read', state: 'completed', startedAt: 1, endedAt: 2 }] }),
      operation({ id: 'queued', cwd, sessionPath, state: 'queued', prompt: { message: 'same', images } }),
      operation({ id: 'queued-other', cwd, sessionPath, state: 'queued', prompt: { message: 'same', images: [] } })
    ]
    const originalFile = JSON.stringify({ version: 1, runs: originalRuns, queuePauses })
    await writeFile(file, originalFile)

    const store = new RunStore(file)
    await store.load()
    expect(await readFile(file, 'utf8')).toBe(originalFile)
    expect(store.get('done')).toMatchObject(originalRuns[0])
    expect(store.get('queued')).toMatchObject({ id: 'queued', state: 'queued', prompt: { message: 'same', images } })
    expect(store.get('queued-other')).toMatchObject({ id: 'queued-other', state: 'queued' })
    expect(store.get('queued')).toMatchObject(originalRuns[1])
    expect(store.get('queued-other')).toMatchObject(originalRuns[2])
    expect(store.list({ cwd, sessionPath }).map((run) => run.id)).toEqual(['done', 'queued', 'queued-other'])
    store.create(operation({ id: 'new-queue', cwd, sessionPath, state: 'queued', createdAt: 200 }))
    store.update('queued', (run) => { run.state = 'discarded'; run.stopReason = 'queue-edited' })
    expect(store.get('queued')?.prompt.images).toEqual(images)
    expect(store.get('queued-other')?.state).toBe('queued')
    expect(store.get('new-queue')?.state).toBe('queued')
    await store.flush()

    const disk = JSON.parse(await readFile(file, 'utf8'))
    expect(disk).toEqual({ version: 1, usageReceipts: [], usageReplayFloor: 0,
      runs: ['done', 'queued', 'queued-other', 'new-queue'].map(id => store.get(id)) })
    expect(disk).not.toHaveProperty('queuePauses')
    const restored = new RunStore(file)
    await restored.load()
    expect(restored.get('done')).toEqual(store.get('done'))
    expect(restored.get('queued')).toEqual(store.get('queued'))
    expect(restored.get('new-queue')).toEqual(store.get('new-queue'))
    expect(restored.get('queued-other')).toEqual(store.get('queued-other'))
  })

  it('worktree deletion checks the full cwd ledger beyond the latest page', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-runs-'))
    roots.push(root)
    const store = new RunStore(join(root, 'runs.json'))
    await store.load()
    store.create(operation({ id: 'old-pending', cwd: root, state: 'queued', createdAt: 1 }))
    for (let n = 0; n < 110; n++) store.create(operation({ id: `done-${n}`, cwd: root, state: 'completed', createdAt: n + 2 }))
    expect(store.list({ cwd: root, limit: 100 }).every((run) => run.state === 'completed')).toBe(true)
    expect(store.hasUnsettledCwdRuns(root)).toBe(true)
    expect(store.hasUnsettledCwdRuns(join(root, 'other'))).toBe(false)
    store.update('old-pending', (run) => { run.state = 'discarded' })
    expect(store.hasUnsettledCwdRuns(root)).toBe(false)
    await store.flush()
  })

  it('persists updates atomically and filters by project', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-runs-'))
    roots.push(root)
    const file = join(root, 'runs.json')
    const store = new RunStore(file)
    await store.load()
    store.create(operation())
    store.update('run-1', (run) => {
      run.state = 'completed'
      run.usage.total = 42
      run.contextUsagePending = true
    })
    await store.flush()

    const parsed = JSON.parse(await readFile(file, 'utf8')) as { runs: RunOperation[] }
    expect(parsed.runs[0]).toMatchObject({ id: 'run-1', state: 'completed' })
    expect(store.list({ cwd: '/tmp/project' })[0].usage.total).toBe(42)
    expect(store.list({ cwd: '/tmp/other' })).toEqual([])
    const restored = new RunStore(file)
    await restored.load()
    expect(restored.get('run-1')?.contextUsagePending).toBe(true)
    expect(restored.get('run-1')?.contextPressure).toBeUndefined()
  })

  it('filters queue-only metrics before limiting without changing recovery queries', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-runs-'))
    roots.push(root)
    const store = new RunStore(join(root, 'runs.json'))
    await store.load()
    store.create(operation({ id: 'active', state: 'running', createdAt: 1, agentStartedAt: 1 }))
    store.create(operation({ id: 'finished', state: 'completed', createdAt: 2, agentStartedAt: 2 }))
    for (let n = 0; n < 30; n++) store.create(operation({ id: `queued-${n}`, state: 'queued', createdAt: 100 + n }))
    store.create(operation({ id: 'discarded', state: 'discarded', createdAt: 200 }))
    expect(store.list({ metricsOnly: true, limit: 1 }).map((run) => run.id)).toEqual(['active'])
    expect(store.list({ metricsOnly: true }).map((run) => run.id)).toEqual(['active', 'finished'])
    expect(store.list().some((run) => run.state === 'queued')).toBe(true)
    expect(store.list()[0].id).toBe('discarded')
    await store.flush()
  })

  it.each(['queued', 'dispatching', 'running', 'ending'] as const)(
    'detects an older %s run outside the latest 100 displayed session runs without mutating the ledger',
    async (state) => {
      const root = await mkdtemp(join(tmpdir(), 'pion-runs-'))
      roots.push(root)
      const file = join(root, 'runs.json')
      const sessionPath = join(root, 'current.jsonl')
      const store = new RunStore(file)
      await store.load()
      const runs = [store.create(operation({ id: 'old-unsettled', sessionPath, state, createdAt: 1 }))]
      for (let n = 0; n < 101; n++) {
        runs.push(store.create(operation({
          id: `finished-${n}`, sessionPath, state: 'completed', createdAt: 100 + n
        })))
      }
      await store.flush()
      const persisted = await readFile(file, 'utf8')
      const changed = vi.fn()
      const unsubscribe = store.onChanged(changed)

      const displayed = store.list({ sessionPath, limit: 100 })
      expect(displayed).toHaveLength(100)
      expect(displayed.every((run) => run.state === 'completed')).toBe(true)
      expect(displayed.some((run) => run.id === 'old-unsettled')).toBe(false)
      expect(store.hasUnsettledSessionRuns(sessionPath)).toBe(true)
      expect(store.hasUnsettledSessionRuns(sessionPath)).toBe(true)
      expect(runs.map((run) => store.get(run.id))).toEqual(runs)
      expect(changed).not.toHaveBeenCalled()
      unsubscribe()
      await store.flush()
      expect(await readFile(file, 'utf8')).toBe(persisted)
    }
  )

  it('does not block terminal or missing sessions for unsettled runs belonging to another or no session', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-runs-'))
    roots.push(root)
    const file = join(root, 'runs.json')
    const sessionPath = join(root, 'current.jsonl')
    const otherPath = join(root, 'other.jsonl')
    const store = new RunStore(file)
    await store.load()
    const runs = (['completed', 'aborted', 'failed', 'interrupted', 'discarded'] as const).map((state) =>
      store.create(operation({ id: `terminal-${state}`, sessionPath, state }))
    )
    for (const state of ['queued', 'dispatching', 'running', 'ending'] as const) {
      runs.push(store.create(operation({ id: `other-${state}`, sessionPath: otherPath, state })))
      runs.push(store.create(operation({ id: `unassigned-${state}`, state })))
    }
    await store.flush()
    const persisted = await readFile(file, 'utf8')
    const changed = vi.fn()
    const unsubscribe = store.onChanged(changed)

    expect(store.hasUnsettledSessionRuns(sessionPath)).toBe(false)
    expect(store.hasUnsettledSessionRuns(join(root, 'missing.jsonl'))).toBe(false)
    expect(store.hasUnsettledSessionRuns(otherPath)).toBe(true)
    expect(store.hasUnsettledSessionRuns(sessionPath)).toBe(false)
    expect(runs.map((run) => store.get(run.id))).toEqual(runs)
    expect(changed).not.toHaveBeenCalled()
    unsubscribe()
    await store.flush()
    expect(await readFile(file, 'utf8')).toBe(persisted)
  })

  it('marks uncertain active runs interrupted without replaying queued prompts', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-runs-'))
    roots.push(root)
    const file = join(root, 'runs.json')
    await writeFile(file, JSON.stringify({
      version: 1,
      runs: [
        operation({ id: 'active', state: 'running', tools: [{
          toolCallId: 'tool-1', name: 'bash', state: 'running', startedAt: Date.now() - 100
        }] }),
        operation({ id: 'queued', state: 'queued' })
      ]
    }))

    const store = new RunStore(file)
    await store.load()

    expect(store.get('active')).toMatchObject({ state: 'interrupted' })
    expect(store.get('active')?.tools[0].state).toBe('interrupted')
    expect(store.get('queued')).toMatchObject({ state: 'queued' })
  })
})
