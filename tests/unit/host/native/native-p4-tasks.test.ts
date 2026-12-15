import { describe, expect, it, vi } from 'vitest'
import { createNativeP4TasksDomain, type NativeP4TasksPorts } from '../../../../src/host/native/business/tasks'
import { parseNativeP4TaskArgs, type NativeP4TaskScope } from '../../../../src/shared/desktop-protocol/native-p4-tasks'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'
import type { RunOperation } from '../../../../src/shared/operations'
import type { SubagentSessionSnapshot } from '../../../../src/shared/subagent-sessions'

const scope: NativeP4TaskScope = { cwd: '/project', sessionPath: '/sessions/a', sessionId: 'a', backendId: 'display-backend', usageBackendId: 'usage-backend', revision: 3 }
function setup() {
  let current: NativeP4TaskScope | null = { ...scope }
  const context: NativeBusinessContext = { ownerId: 8, intentRevision: 1,
    target: { cwd: scope.cwd, sessionPath: scope.sessionPath, sessionId: scope.sessionId, selectionRevision: 1 }, assertCurrent: vi.fn() }
  const ports: NativeP4TasksPorts = {
    existingScope: () => current, getRunTelemetry: vi.fn(() => []),
    getSubagentSessions: vi.fn(() => ({ revision: 1, sessions: [] })), getSubagentSession: vi.fn(() => null)
  }
  return { ports, context, setScope: (next: NativeP4TaskScope | null) => { current = next }, domain: createNativeP4TasksDomain(ports) }
}
const usage = { input: 1, output: 2, cacheRead: 0, cacheWrite: 0, reasoning: 0, total: 3, costUsd: 0.01 }
function record(id: string, state: RunOperation['state'] = 'completed'): RunOperation {
  return { id, cwd: scope.cwd, sessionPath: scope.sessionPath, sessionId: scope.sessionId, usageBackendId: scope.usageBackendId,
    kind: 'prompt', state, createdAt: 1, revision: 1, prompt: { message: 'PRIVATE PROMPT', images: [{ type: 'image', data: 'SECRET', mimeType: 'image/png' }] },
    promptPreview: 'PRIVATE PREVIEW', tools: [], compactions: [], usage }
}
const child: SubagentSessionSnapshot = { id: 'child', backendId: scope.backendId, runtimeId: 'runtime', parentToolCallId: 'call',
  cwd: scope.cwd, parentSessionId: scope.sessionId, parentSessionPath: scope.sessionPath, name: 'reader', status: 'completed', revision: 4,
  truncated: false, retentionRemainingMs: 900, rows: [{ id: 'row', kind: 'assistant', text: 'read-only' }] }

describe('native P4 tasks domain', () => {
  it('routes explicit edits to the captured backend and preserves reads', async () => {
    const { domain, ports, context } = setup()
    ports.editTask = vi.fn(async () => {})
    for (const change of [{ action: 'create', subject: '手动新增', description: '' }, { action: 'start', id: 4 }]) {
      expect(await domain.execute('edit', { backendId: scope.backendId, change }, context)).toEqual({ status: 'applied' })
      expect(ports.editTask).toHaveBeenCalledWith(context, scope.backendId, change)
    }
    expect(() => parseNativeP4TaskArgs('edit', { backendId: scope.backendId, change: { action: 'start' } })).toThrow()
  })
  it('has a task operation and argument allowlist', () => {
    const { domain } = setup()
    expect(domain.operations).toEqual(['snapshot', 'edit', 'history.read', 'run.detail', 'subagent.list', 'subagent.detail', 'subagent.sidebar'])
    expect(() => parseNativeP4TaskArgs('subagent.stop', {})).toThrow()
    expect(() => parseNativeP4TaskArgs('history.read', {})).toThrow()
    expect(parseNativeP4TaskArgs('snapshot', { prompt: 'x', target: { cwd: '/other' }, sourceRevision: 'foreign' })).toEqual({})
    expect(() => parseNativeP4TaskArgs('run.detail', { id: 'x', backendId: scope.backendId, revision: -1 })).toThrow()
  })
  it('distinguishes missing task facts from an authoritative empty snapshot', async () => {
    const { domain, ports, context } = setup()
    expect(await domain.execute('snapshot', {}, context)).toMatchObject({ taskState: 'unavailable' })
    ports.readTaskSnapshot = () => ({ scope, tasks: [] })
    expect(await domain.execute('snapshot', {}, context)).toMatchObject({ taskState: 'available', tasks: [] })
  })
  it('projects dependency IDs and reasons for both live and historical cards', async () => {
    const { domain, ports, context } = setup()
    const live = [{ id: 2, title: 'Ship', status: 'blocked' as const, blockedBy: [1], reason: 'No build' }]
    const history = [{ ...live[0], status: 'waiting' as const, reason: 'Approval' }]
    ports.readTaskSnapshot = () => ({ scope, tasks: live })
    ports.readPersistedTaskDisplay = async () => ({ status: 'persisted-display',
      target: { ...context.target!, sessionPath: scope.sessionPath, sessionId: scope.sessionId },
      sourceRevision: `nh1:${'a'.repeat(64)}`, leafId: 'leaf', tasks: history })
    expect(await domain.execute('snapshot', {}, context)).toMatchObject({
      tasks: live, persistedDisplay: { tasks: history }
    })
  })
  it('does no reads for an unverified selection', async () => {
    const { domain, ports, context } = setup()
    const result = await domain.execute('snapshot', {}, { ...context, target: { ...context.target!, cwd: '/other' } })
    expect(result).toEqual({ status: 'unavailable', reason: 'scope-unverified' })
    expect(ports.getRunTelemetry).not.toHaveBeenCalled()
    expect(ports.getSubagentSessions).not.toHaveBeenCalled()
  })
  it('reads a display-only historical branch without any existing backend', async () => {
    const { domain, ports, context, setScope } = setup()
    setScope(null)
    const persistedDisplay = { status: 'persisted-display' as const, target: { ...context.target!, sessionPath: scope.sessionPath, sessionId: scope.sessionId },
      sourceRevision: `nh1:${'a'.repeat(64)}`, leafId: 'leaf', tasks: [] }
    ports.readPersistedTaskDisplay = vi.fn(async ctx => { ctx.assertCurrent(); return persistedDisplay })
    expect(await domain.execute('snapshot', {}, context)).toEqual({ status: 'persisted-display', persistedDisplay,
      taskState: 'unavailable', runsState: 'unavailable', childrenState: 'unavailable' })
    expect(ports.getRunTelemetry).not.toHaveBeenCalled()
    expect(ports.getSubagentSessions).not.toHaveBeenCalled()
    await domain.execute('subagent.list', {}, context)
    expect(ports.readPersistedTaskDisplay).toHaveBeenCalledTimes(1)
  })
  it('keeps historical display separate from missing live authority and actual run facts', async () => {
    const { domain, ports, context } = setup()
    ports.getRunTelemetry = () => [record('actual')]
    ports.readPersistedTaskDisplay = async () => ({ status: 'persisted-display', target: { ...context.target!, sessionPath: scope.sessionPath, sessionId: scope.sessionId },
      sourceRevision: `nh1:${'a'.repeat(64)}`, leafId: null, tasks: [] })
    expect(await domain.execute('snapshot', {}, context)).toMatchObject({ taskState: 'unavailable',
      persistedDisplay: { status: 'persisted-display', tasks: [] }, runs: [{ id: 'actual' }] })
  })
  it('keeps real run facts independent of a failed history reader and does not synthesize clear', async () => {
    const { domain, ports, context } = setup()
    ports.getRunTelemetry = () => [record('actual')]
    ports.readPersistedTaskDisplay = async () => { throw new Error('history unavailable') }
    const result = await domain.execute('snapshot', {}, context)
    expect(result).toMatchObject({ taskState: 'unavailable', runs: [{ id: 'actual' }] })
    expect(result).not.toHaveProperty('persistedDisplay')
    expect(result).not.toHaveProperty('tasks')
  })
  it('rejects old selection and mismatched branch display receipts', async () => {
    const { domain, ports, context, setScope } = setup()
    setScope(null)
    const result = { status: 'persisted-display' as const, target: { ...context.target!, sessionPath: scope.sessionPath, sessionId: scope.sessionId },
      sourceRevision: `nh1:${'b'.repeat(64)}`, leafId: 'leaf', tasks: [] }
    ports.readPersistedTaskDisplay = async () => ({ ...result, target: { ...result.target, selectionRevision: 2 } })
    await expect(domain.execute('snapshot', {}, context)).rejects.toThrow('history scope changed')
    ports.readPersistedTaskDisplay = async () => {
      context.assertCurrent = () => { throw new Error('old selection') }
      return result
    }
    await expect(domain.execute('snapshot', {}, context)).rejects.toThrow('old selection')
  })
  it('keeps queued and foreign incarnation records out before the metrics window', async () => {
    const { domain, ports, context } = setup()
    ports.getRunTelemetry = () => [record('queue', 'queued'), { ...record('foreign'), usageBackendId: 'retired' }, record('actual')]
    const result = await domain.execute('snapshot', {}, context) as { runs: unknown[] }
    expect(result.runs).toHaveLength(1)
    expect(result.runs[0]).toMatchObject({ id: 'actual', usage })
    expect(JSON.stringify(result)).not.toMatch(/PRIVATE|SECRET|promptPreview|checkpoint/)
  })
  it('keeps usage backend unknown distinct from the display incarnation', async () => {
    const { domain, ports, context, setScope } = setup()
    setScope({ ...scope, usageBackendId: undefined })
    ports.getRunTelemetry = () => [record('actual')]
    expect(await domain.execute('snapshot', {}, context)).toMatchObject({ runsState: 'unavailable', runs: [] })
  })
  it('rejects backend/revision changes across an awaited cached read', async () => {
    const { domain, ports, context, setScope } = setup()
    ports.readTaskSnapshot = async () => { setScope({ ...scope, revision: 4 }); return { scope, tasks: [] } }
    await expect(domain.execute('snapshot', {}, context)).rejects.toThrow('scope changed')
  })
  it('uses exact original owner APIs without renewing child TTL or leaking private fields', async () => {
    const { domain, ports, context } = setup()
    ports.getSubagentSessions = vi.fn(() => ({ revision: 9, sessions: [child, { ...child, id: 'other', parentSessionPath: '/sessions/b' }] }))
    ports.getSubagentSession = vi.fn(() => ({ ...child, nonce: 'PRIVATE' } as SubagentSessionSnapshot))
    const list = await domain.execute('subagent.list', {}, context) as { sessions: unknown[] }
    expect(list.sessions).toHaveLength(1)
    const result = await domain.execute('subagent.detail', { id: child.id, backendId: scope.backendId, revision: scope.revision }, context)
    expect(ports.getSubagentSession).toHaveBeenCalledWith('child', scope.backendId, 8)
    expect(result).toMatchObject({ readOnly: true, session: { retentionRemainingMs: 900, rows: child.rows } })
    expect(JSON.stringify(result)).not.toContain('PRIVATE')
    expect(ports.getSubagentSessions).toHaveBeenCalledWith(8)
  })
  it('lists retained children across projects, reading only the selected incarnation and changed body', async () => {
    const { domain, ports, context, setScope } = setup()
    setScope(null)
    const other = { ...child, cwd: '/b', parentSessionPath: '/b/s', backendId: 'other', nonce: 'PRIVATE' }
    const owner = { ...context, target: null }
    ports.getSubagentSessions = vi.fn(() => ({ revision: 9, sessions: [child, other, { ...child, parentSessionPath: undefined }] }))
    ports.getSubagentSession = vi.fn(() => other)
    const read = (args: unknown) => domain.execute('subagent.sidebar', args, owner)
    expect(await read({})).toMatchObject({ readOnly: true, sessions: [{ backendId: child.backendId }, { backendId: 'other' }] })
    await read(other)
    await read({ ...other, runtimeId: 'retired', revision: 0 })
    expect(ports.getSubagentSession).not.toHaveBeenCalled()
    const result = await read({ id: other.id, backendId: other.backendId, runtimeId: other.runtimeId,
      parentToolCallId: other.parentToolCallId, revision: null })
    expect(result).toMatchObject({ session: { backendId: 'other', rows: child.rows } })
    expect(ports.getSubagentSession).toHaveBeenCalledWith('child', 'other', 8)
    expect(JSON.stringify(result)).not.toContain('PRIVATE')
    expect(JSON.stringify(result).match(/read-only/g)).toHaveLength(1)
    expect(ports.getRunTelemetry).not.toHaveBeenCalled()
  })
  it('rejects stale clicks, retired domains and hidden/expired details', async () => {
    const { domain, ports, context } = setup()
    await expect(domain.execute('run.detail', { id: 'x', backendId: scope.backendId, revision: 2 }, context)).rejects.toThrow('Stale')
    expect(await domain.execute('subagent.detail', { id: 'child', backendId: scope.backendId, revision: 3 }, context)).toEqual({ status: 'unavailable', reason: 'not-retained' })
    expect(ports.getSubagentSession).not.toHaveBeenCalled()
    domain.retire?.()
    await expect(domain.execute('snapshot', {}, context)).rejects.toThrow('retired')
  })
})
